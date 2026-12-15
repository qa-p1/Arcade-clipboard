use crate::model::{
    HistoryItem, PeerRecord, WireItem, DEFAULT_MAX_ITEMS, DEFAULT_MAX_STORAGE_MB,
    DEFAULT_RETENTION_HOURS,
};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use rand::{rngs::OsRng, RngCore};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const SCHEMA_VERSION: i64 = 4;
const AAD_VERSION: i64 = 3;
const RICH_AAD_VERSION: i64 = 4;
const MAX_RETAINED_ITEMS: usize = 10_000;
const MAX_SYNC_SEEN: i64 = 100_000;
const MAX_DELETED_TOMBSTONES: i64 = 100_000;
const MAX_REVOCATION_TOMBSTONES: i64 = 10_000;
const MAX_SOURCE_NAME_BYTES: usize = 128;
const MIN_STORAGE_MB: u64 = 16;
const MAX_STORAGE_MB: u64 = 65_536;
const MAX_ITEM_LIFETIME_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const MAX_FUTURE_CLOCK_SKEW_MS: i64 = 5 * 60 * 1000;
const MAX_TOMBSTONE_AGE_MS: i64 = 31 * 24 * 60 * 60 * 1000;
/// Pin revisions advance by one per pin change across the mesh. A revision
/// further ahead of this device's clock than this did not come from use; one
/// at the limit would leave no revisions for anyone's later pins.
const MAX_PIN_REVISION_STEP: u64 = 1 << 32;
const HASH_PRIVACY_SCRUB_MARKER: &str = "hash_privacy_scrub_pending_v3";

/// Matching `(item ID, pinned)` pairs and the newest item ID in history.
pub type SameContent = (Vec<(String, bool)>, Option<String>);

pub struct Store {
    conn: Connection,
    key: [u8; 32],
}

impl Store {
    /// Authenticate a migrated credential without running migrations, expiry,
    /// PRAGMA writes, or preview-cache repairs against an unverified database.
    #[cfg(not(target_os = "android"))]
    pub(crate) fn verify_recovery_identity(
        path: &Path,
        identity: &crate::secret::IdentityMaterial,
    ) -> Result<(), String> {
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(db_error)?;
        // Read the WAL as well as the main file, in one consistent snapshot.
        conn.execute_batch("BEGIN").map_err(db_error)?;
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(db_error)?;
        if !(3..=SCHEMA_VERSION).contains(&version) {
            return Err("Migrated history cannot safely authenticate this identity".into());
        }
        let store = Self {
            conn,
            key: identity.database_key,
        };
        let item_id: Option<String> = store
            .conn
            .query_row(
                "SELECT id FROM items ORDER BY created_at DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        if let Some(id) = &item_id {
            store.item(id)?.ok_or("Migrated history item is missing")?;
        }
        if let Some(mesh_id) = store.meta("mesh_id")? {
            uuid::Uuid::parse_str(&mesh_id).map_err(|_| "Stored mesh identity is invalid")?;
            let public = crate::crypto::decode(
                &store
                    .meta("owner_signing_public")?
                    .ok_or("Mesh signing identity is missing")?,
            )?;
            let owner = store
                .meta("owner_device_id")?
                .ok_or("Mesh owner is missing")?;
            uuid::Uuid::parse_str(&owner).map_err(|_| "Stored mesh owner identity is invalid")?;
            let name = store.meta("device_name")?.ok_or("Device name is missing")?;
            let peers = store.devices()?;
            let own = peers
                .iter()
                .find(|peer| peer.device_id == identity.device_id.to_string())
                .ok_or("Secure identity does not belong to this mesh")?;
            let certificate = &own.certificate.certificate;
            if own.static_public != identity.static_public
                || certificate.device_id != own.device_id
                || crate::crypto::decode(&certificate.static_public)? != identity.static_public
                || certificate.mesh_id != mesh_id
                || certificate.device_name != name
                || own.revoked
            {
                return Err("Secure identity does not match the stored mesh membership".into());
            }
            crate::crypto::verify_member(&public, &own.certificate)?;
            let owner_peer = peers
                .iter()
                .find(|peer| peer.device_id == owner && peer.owner && !peer.revoked)
                .ok_or("Mesh owner membership is missing")?;
            if owner_peer.certificate.certificate.mesh_id != mesh_id
                || owner_peer.certificate.certificate.device_id != owner
            {
                return Err("Mesh owner membership is inconsistent".into());
            }
            crate::crypto::verify_member(&public, &owner_peer.certificate)?;
            if own.device_id == owner {
                let secret = identity
                    .owner_signing_secret
                    .ok_or("Secure mesh signing identity is missing")?;
                if ed25519_dalek::SigningKey::from_bytes(&secret)
                    .verifying_key()
                    .as_bytes()
                    .as_slice()
                    != public
                {
                    return Err("Secure mesh signing identity does not match".into());
                }
            }
        } else if item_id.is_none() {
            // Neither encrypted content nor signed membership can bind an
            // empty, unpaired database to a candidate. Never guess or reset it.
            return Err("Empty unpaired history cannot authenticate a migrated identity".into());
        }
        Ok(())
    }

    pub fn open(path: &Path, key: [u8; 32]) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create data folder: {e}"))?;
        }
        let mut conn = Connection::open(path)
            .map_err(|e| format!("Could not open local history database: {e}"))?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(db_error)?;
        // Keep the write-ahead log small (the audit saw 7.7 MB for 14 clips).
        conn.pragma_update(None, "journal_size_limit", 1_048_576)
            .map_err(db_error)?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(db_error)?;
        conn.pragma_update(None, "secure_delete", "ON")
            .map_err(db_error)?;
        let schema_version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(db_error)?;
        if schema_version > SCHEMA_VERSION {
            return Err("Local history database was created by a newer app version".into());
        }
        if schema_version == 0 && table_exists(&conn, "items")? {
            if column_exists(&conn, "items", "aad_version")? {
                migrate_hashes_v2_to_v3(&mut conn, &key)?;
            } else {
                migrate_aad_v1_to_v2(&mut conn, &key)?;
                migrate_hashes_v2_to_v3(&mut conn, &key)?;
            }
        } else if schema_version == 0 {
            let tx = conn.transaction().map_err(db_error)?;
            create_schema_v3(&tx)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(db_error)?;
            tx.commit().map_err(db_error)?;
        } else if schema_version == 1 {
            migrate_aad_v1_to_v2(&mut conn, &key)?;
            migrate_hashes_v2_to_v3(&mut conn, &key)?;
        } else if schema_version == 2 {
            migrate_hashes_v2_to_v3(&mut conn, &key)?;
        } else if schema_version == 3 {
            let tx = conn.transaction().map_err(db_error)?;
            ensure_support_schema(&tx)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(db_error)?;
            tx.commit().map_err(db_error)?;
        }
        if conn
            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .map_err(db_error)?
            != SCHEMA_VERSION
        {
            return Err("Local history database schema version is invalid".into());
        }
        if hash_privacy_scrub_pending(&conn)? {
            compact_after_hash_migration(&conn)?;
            conn.execute("DELETE FROM meta WHERE key=?1", [HASH_PRIVACY_SCRUB_MARKER])
                .map_err(db_error)?;
        }
        ensure_support_schema(&conn)?;
        let mut store = Self { conn, key };
        store.expire()?;
        Ok(store)
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0))
            .optional()
            .map_err(db_error)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), String> {
        self.conn.execute("INSERT INTO meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, value]).map_err(db_error)?;
        Ok(())
    }

    pub fn setting<T: std::str::FromStr>(&self, key: &str, fallback: T) -> T {
        self.conn
            .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
                r.get::<_, String>(0)
            })
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(fallback)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.conn.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, value]).map_err(db_error)?;
        Ok(())
    }

    pub fn capture(&mut self, item: &WireItem, max_items: usize) -> Result<bool, String> {
        self.expire()?;
        let pinned = self.pin_state(&item.id)?.is_some_and(|state| state.pinned);
        validate_wire_item_with_pin(item, pinned)?;
        if self.was_deleted(&item.id)? {
            return Ok(false);
        }
        let content_tag = keyed_content_tag(&self.key, &item.content_hash);
        let seen_tag: Option<String> = self
            .conn
            .query_row(
                "SELECT content_tag FROM sync_seen WHERE item_id=?1",
                [&item.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_error)?;
        if let Some(tag) = seen_tag {
            if tag != content_tag {
                return Err("An item ID was replayed with different content".into());
            }
            return Ok(false);
        }
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT content_tag FROM items WHERE id=?1",
                [&item.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_error)?;
        if let Some(tag) = existing {
            if tag != content_tag {
                return Err("An item ID was reused with different content".into());
            }
            return Ok(false);
        }
        let cipher = XChaCha20Poly1305::new((&self.key).into());
        let mut nonce = [0u8; 24];
        OsRng.fill_bytes(&mut nonce);
        let aad_version = if item.representations.is_empty() && item.origin_signature.is_empty() {
            AAD_VERSION
        } else {
            RICH_AAD_VERSION
        };
        let mut aad = item_aad(item, &content_tag);
        if aad_version == RICH_AAD_VERSION {
            aad.extend_from_slice(b":representations:v1");
        }
        let stored_payload = if item.representations.is_empty() && item.origin_signature.is_empty()
        {
            item.text.as_bytes().to_vec()
        } else {
            serde_json::to_vec(&crate::payload::StoredPayload {
                origin_signature: item.origin_signature.clone(),
                text: item.text.clone(),
                representations: item.representations.clone(),
            })
            .map_err(|_| "Could not encode local clipboard payload".to_string())?
        };
        let ciphertext = cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &stored_payload,
                    aad: &aad,
                },
            )
            .map_err(|_| "Could not encrypt clipboard content for local storage".to_string())?;
        let seen_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM sync_seen", [], |r| r.get(0))
            .map_err(db_error)?;
        if seen_count >= MAX_SYNC_SEEN {
            return Err(
                "This profile reached its replay-protection capacity; refusing new clipboard items"
                    .into(),
            );
        }
        let preview = history_preview(item)?;
        let mut preview_aad = aad.clone();
        preview_aad.extend_from_slice(b":preview:v1:");
        preview_aad.extend_from_slice(&nonce);
        let preview_bytes = serde_json::to_vec(&preview)
            .map_err(|_| "Could not encode clipboard preview".to_string())?;
        let mut preview_nonce = [0u8; 24];
        OsRng.fill_bytes(&mut preview_nonce);
        let preview_ciphertext = cipher
            .encrypt(
                &XNonce::from(preview_nonce),
                Payload {
                    msg: &preview_bytes,
                    aad: &preview_aad,
                },
            )
            .map_err(|_| "Could not encrypt clipboard preview".to_string())?;
        let tx = self.conn.transaction().map_err(db_error)?;
        tx.execute(
            "INSERT INTO items(id,origin_device,protocol_version,sender_sequence,source_name,created_at,expires_at,kind,content_tag,nonce,ciphertext,pinned,aad_version)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?13,?12)",
            params![item.id,item.origin_device,item.protocol_version,item.sender_sequence,item.source_name,item.created_at,item.expires_at,item.kind,content_tag,nonce.as_slice(),ciphertext,aad_version,pinned],
        ).map_err(db_error)?;
        tx.execute(
            "INSERT INTO item_previews(id,nonce,ciphertext) VALUES(?1,?2,?3)",
            params![item.id, preview_nonce.as_slice(), preview_ciphertext],
        )
        .map_err(db_error)?;
        tx.execute(
            "INSERT INTO sync_seen(item_id,content_tag,received_at) VALUES(?1,?2,?3)",
            params![item.id, content_tag, now_ms()],
        )
        .map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        self.prune(max_items)?;
        Ok(true)
    }

    pub fn item(&self, id: &str) -> Result<Option<WireItem>, String> {
        let row = self.conn.query_row(
            "SELECT protocol_version,sender_sequence,id,origin_device,source_name,created_at,expires_at,kind,content_tag,nonce,ciphertext,aad_version FROM items WHERE id=?1",
            [id], |r| Ok((r.get::<_, u16>(0)?,r.get::<_, u64>(1)?,r.get::<_, String>(2)?,r.get::<_, String>(3)?,r.get::<_, String>(4)?,r.get::<_, i64>(5)?,r.get::<_, i64>(6)?,r.get::<_, String>(7)?,r.get::<_, String>(8)?,r.get::<_, Vec<u8>>(9)?,r.get::<_, Vec<u8>>(10)?,r.get::<_, i64>(11)?))
        ).optional().map_err(db_error)?;
        row.map(
            |(
                protocol_version,
                sender_sequence,
                id,
                origin_device,
                source_name,
                created_at,
                expires_at,
                kind,
                content_tag,
                nonce,
                ciphertext,
                aad_version,
            )| {
                let cipher = XChaCha20Poly1305::new((&self.key).into());
                let nonce = checked_nonce(&nonce)?;
                let aad = item_aad_for_row(
                    aad_version,
                    protocol_version,
                    sender_sequence,
                    &id,
                    &origin_device,
                    &source_name,
                    created_at,
                    expires_at,
                    &kind,
                    &content_tag,
                )?;
                let bytes = cipher
                    .decrypt(
                        nonce,
                        Payload {
                            msg: &ciphertext,
                            aad: &aad,
                        },
                    )
                    .map_err(|_| {
                        "Clipboard history failed local authentication; the item was not returned"
                            .to_string()
                    })?;
                let (text, representations, origin_signature) = if aad_version == RICH_AAD_VERSION {
                    let payload: crate::payload::StoredPayload = serde_json::from_slice(&bytes)
                        .map_err(|_| "Stored clipboard representations are invalid".to_string())?;
                    (
                        payload.text,
                        payload.representations,
                        payload.origin_signature,
                    )
                } else {
                    (
                        String::from_utf8(bytes).map_err(|_| {
                            "Stored clipboard content is not valid UTF-8".to_string()
                        })?,
                        Vec::new(),
                        String::new(),
                    )
                };
                let content_hash = crate::payload::content_hash(&text, &representations);
                if keyed_content_tag(&self.key, &content_hash) != content_tag {
                    return Err("Stored clipboard content hash is invalid".into());
                }
                Ok(WireItem {
                    protocol_version,
                    id,
                    origin_device,
                    sender_sequence,
                    source_name,
                    created_at,
                    expires_at,
                    text,
                    kind,
                    content_hash,
                    representations,
                    origin_signature,
                })
            },
        )
        .transpose()
    }

    pub fn active_item_ids(&mut self, limit: usize) -> Result<Vec<String>, String> {
        self.expire()?;
        let mut statement = self.conn.prepare("SELECT id FROM items WHERE pinned=1 OR expires_at>strftime('%s','now')*1000 ORDER BY created_at ASC LIMIT ?1").map_err(db_error)?;
        let rows = statement
            .query_map([limit.clamp(1, MAX_RETAINED_ITEMS) as i64], |row| {
                row.get(0)
            })
            .map_err(db_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db_error)
    }

    pub fn next_sequence(&self) -> Result<u64, String> {
        let current: u64 = self
            .meta("local_sequence")?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if current >= i64::MAX as u64 {
            return Err("Clipboard origin sequence is exhausted".into());
        }
        let next = current + 1;
        self.set_meta("local_sequence", &next.to_string())?;
        Ok(next)
    }

    pub fn history(
        &mut self,
        query: Option<&str>,
        limit: usize,
    ) -> Result<Vec<HistoryItem>, String> {
        self.history_until(query, limit, &|| false)
    }

    /// History rows, newest first, optionally filtered. Clips are encrypted,
    /// so a search reads every retained row: each row's metadata and small
    /// preview record come from one query, and `stop` (checked every 64
    /// rows) lets a newer search end this one early.
    pub fn history_until(
        &mut self,
        query: Option<&str>,
        limit: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<HistoryItem>, String> {
        let needle = query.unwrap_or_default().trim().to_lowercase();
        self.history_filtered(limit, stop, &|item| {
            needle.is_empty()
                || contains_folded(&item.text, &needle)
                || contains_folded(&item.source_name, &needle)
                || contains_folded(&item.kind, &needle)
                || item.representations.iter().any(|representation| {
                    contains_folded(representation.name.as_deref().unwrap_or_default(), &needle)
                })
        })
    }

    /// History rows, newest first (pinned first), that `keep` accepts; the
    /// rest as [`Store::history_until`].
    pub fn history_filtered(
        &mut self,
        limit: usize,
        stop: &dyn Fn() -> bool,
        keep: &dyn Fn(&HistoryItem) -> bool,
    ) -> Result<Vec<HistoryItem>, String> {
        self.expire()?;
        let limit = limit.clamp(1, MAX_RETAINED_ITEMS);
        let cipher = XChaCha20Poly1305::new((&self.key).into());
        let mut statement = self
            .conn
            .prepare(
                "SELECT i.id,i.pinned,i.protocol_version,i.sender_sequence,i.origin_device,i.source_name,
                        i.created_at,i.expires_at,i.kind,i.content_tag,i.nonce,i.aad_version,p.nonce,p.ciphertext
                 FROM items i LEFT JOIN item_previews p ON p.id=i.id
                 ORDER BY i.pinned DESC,i.created_at DESC,i.id DESC LIMIT ?1",
            )
            .map_err(db_error)?;
        let mut rows = statement
            .query([MAX_RETAINED_ITEMS as i64])
            .map_err(db_error)?;
        let mut out = Vec::new();
        let mut scanned = 0usize;
        while let Some(row) = rows.next().map_err(db_error)? {
            scanned += 1;
            if scanned.is_multiple_of(64) && stop() {
                break;
            }
            let id: String = row.get(0).map_err(db_error)?;
            let pinned: bool = row.get(1).map_err(db_error)?;
            let cached: Option<Vec<u8>> = row.get(12).map_err(db_error)?;
            let mut item = match cached {
                Some(preview_nonce) => {
                    let item_nonce: Vec<u8> = row.get(10).map_err(db_error)?;
                    checked_nonce(&item_nonce)?;
                    let mut aad = item_aad_for_row(
                        row.get(11).map_err(db_error)?,
                        row.get(2).map_err(db_error)?,
                        row.get(3).map_err(db_error)?,
                        &id,
                        &row.get::<_, String>(4).map_err(db_error)?,
                        &row.get::<_, String>(5).map_err(db_error)?,
                        row.get(6).map_err(db_error)?,
                        row.get(7).map_err(db_error)?,
                        &row.get::<_, String>(8).map_err(db_error)?,
                        &row.get::<_, String>(9).map_err(db_error)?,
                    )?;
                    aad.extend_from_slice(b":preview:v1:");
                    aad.extend_from_slice(&item_nonce);
                    let ciphertext: Vec<u8> = row.get(13).map_err(db_error)?;
                    let bytes = cipher
                        .decrypt(
                            checked_nonce(&preview_nonce)?,
                            Payload {
                                msg: &ciphertext,
                                aad: &aad,
                            },
                        )
                        .map_err(|_| "Clipboard preview failed local authentication".to_string())?;
                    serde_json::from_slice::<HistoryItem>(&bytes)
                        .map_err(|_| "Stored clipboard preview is invalid".to_string())?
                }
                // An older profile's row: upgraded (and cached) as it is read.
                None => match self.history_metadata(&id)? {
                    Some(item) => item,
                    None => continue,
                },
            };
            item.pinned = pinned;
            if !keep(&item) {
                continue;
            }
            item.preview = short_preview(&item.preview);
            out.push(item);
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    fn preview_aad(&self, id: &str) -> Result<Vec<u8>, String> {
        let (version, sequence, origin, name, created, expires, kind, tag, nonce, aad_version) = self.conn.query_row(
            "SELECT protocol_version,sender_sequence,origin_device,source_name,created_at,expires_at,kind,content_tag,nonce,aad_version FROM items WHERE id=?1", [id], |row| Ok((row.get::<_, u16>(0)?,row.get::<_, u64>(1)?,row.get::<_, String>(2)?,row.get::<_, String>(3)?,row.get::<_, i64>(4)?,row.get::<_, i64>(5)?,row.get::<_, String>(6)?,row.get::<_, String>(7)?,row.get::<_, Vec<u8>>(8)?,row.get::<_, i64>(9)?))).map_err(db_error)?;
        checked_nonce(&nonce)?;
        let mut aad = item_aad_for_row(
            aad_version,
            version,
            sequence,
            id,
            &origin,
            &name,
            created,
            expires,
            &kind,
            &tag,
        )?;
        aad.extend_from_slice(b":preview:v1:");
        aad.extend_from_slice(&nonce);
        Ok(aad)
    }

    pub(crate) fn history_metadata(&self, id: &str) -> Result<Option<HistoryItem>, String> {
        let cached = self
            .conn
            .query_row(
                "SELECT nonce,ciphertext FROM item_previews WHERE id=?1",
                [id],
                |row| Ok((row.get::<_, Vec<u8>>(0)?, row.get::<_, Vec<u8>>(1)?)),
            )
            .optional()
            .map_err(db_error)?;
        let aad = self.preview_aad(id)?;
        let cipher = XChaCha20Poly1305::new((&self.key).into());
        if let Some((nonce, ciphertext)) = cached {
            let bytes = cipher
                .decrypt(
                    checked_nonce(&nonce)?,
                    Payload {
                        msg: &ciphertext,
                        aad: &aad,
                    },
                )
                .map_err(|_| "Clipboard preview failed local authentication".to_string())?;
            let preview = serde_json::from_slice(&bytes)
                .map_err(|_| "Stored clipboard preview is invalid".to_string())?;
            return Ok(Some(preview));
        }
        // Older profiles are upgraded one item at a time as their history is
        // read. Subsequent refreshes only decrypt the small preview record.
        let Some(item) = self.item(id)? else {
            return Ok(None);
        };
        let preview = history_preview(&item)?;
        let bytes = serde_json::to_vec(&preview)
            .map_err(|_| "Could not encode clipboard preview".to_string())?;
        let mut nonce = [0u8; 24];
        OsRng.fill_bytes(&mut nonce);
        let ciphertext = cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &bytes,
                    aad: &aad,
                },
            )
            .map_err(|_| "Could not encrypt clipboard preview".to_string())?;
        self.conn
            .execute(
                "INSERT INTO item_previews(id,nonce,ciphertext) VALUES(?1,?2,?3)",
                params![id, nonce.as_slice(), ciphertext],
            )
            .map_err(db_error)?;
        Ok(Some(preview))
    }

    #[cfg(test)]
    pub fn set_pinned(&self, id: &str, pinned: bool) -> Result<bool, String> {
        let changed = self
            .conn
            .execute(
                "UPDATE items SET pinned=?2 WHERE id=?1",
                params![id, pinned as i32],
            )
            .map_err(db_error)?;
        Ok(changed > 0)
    }

    pub fn next_pin_revision(&self) -> Result<u64, String> {
        let revision = self
            .meta("pin_clock")?
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        if revision >= i64::MAX as u64 {
            return Err("Pin revision is exhausted".into());
        }
        Ok(revision + 1)
    }

    pub fn pin_state(&self, id: &str) -> Result<Option<crate::model::SignedPinState>, String> {
        let state: Option<String> = self
            .conn
            .query_row("SELECT state FROM pin_updates WHERE id=?1", [id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(db_error)?;
        state
            .map(|json| {
                serde_json::from_str(&json)
                    .map_err(|_| "Stored pin preference is invalid".to_string())
            })
            .transpose()
    }

    pub fn pin_states(&self) -> Result<Vec<crate::model::SignedPinState>, String> {
        let mut statement = self
            .conn
            .prepare("SELECT state FROM pin_updates ORDER BY id LIMIT 10000")
            .map_err(db_error)?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(db_error)?;
        rows.map(|row| {
            serde_json::from_str(&row.map_err(db_error)?)
                .map_err(|_| "Stored pin preference is invalid".to_string())
        })
        .collect()
    }

    pub fn apply_pin(&mut self, state: &crate::model::SignedPinState) -> Result<bool, String> {
        if uuid::Uuid::parse_str(&state.id).is_err()
            || uuid::Uuid::parse_str(&state.actor_device).is_err()
            || state.revision == 0
            || state.revision > i64::MAX as u64
            || state.changed_at < 0
            || state.changed_at > now_ms().saturating_add(MAX_FUTURE_CLOCK_SKEW_MS)
        {
            return Err("Pin update metadata is invalid".into());
        }
        if self.was_deleted(&state.id)? {
            return Ok(false);
        }
        let local_clock = self.next_pin_revision()?.saturating_sub(1);
        if state.revision > local_clock.saturating_add(MAX_PIN_REVISION_STEP) {
            return Err("Pin update revision is too far ahead of this device".into());
        }
        if let Some(previous) = self.pin_state(&state.id)? {
            if (state.revision, &state.actor_device) < (previous.revision, &previous.actor_device) {
                return Ok(false);
            }
            if (state.revision, &state.actor_device) == (previous.revision, &previous.actor_device)
            {
                if serde_json::to_vec(state).ok() != serde_json::to_vec(&previous).ok() {
                    return Err("A pin revision changed its authenticated preference".into());
                }
                return Ok(false);
            }
        } else {
            let count: i64 = self
                .conn
                .query_row("SELECT COUNT(*) FROM pin_updates", [], |row| row.get(0))
                .map_err(db_error)?;
            if count >= MAX_RETAINED_ITEMS as i64 {
                return Err("Pin preferences reached their storage limit".into());
            }
        }
        let clock = local_clock.max(state.revision);
        let tx = self.conn.transaction().map_err(db_error)?;
        let json = serde_json::to_string(state)
            .map_err(|_| "Could not encode pin preference".to_string())?;
        tx.execute("INSERT INTO pin_updates(id,state) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET state=excluded.state", params![state.id,json]).map_err(db_error)?;
        tx.execute(
            "UPDATE items SET pinned=?2 WHERE id=?1",
            params![state.id, state.pinned],
        )
        .map_err(db_error)?;
        tx.execute("INSERT INTO meta(key,value) VALUES('pin_clock',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [clock.to_string()]).map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        self.expire()?;
        Ok(true)
    }

    pub fn delete_item(&self, id: &str) -> Result<bool, String> {
        if uuid::Uuid::parse_str(id).is_err() {
            return Err("Clipboard item ID must be a valid UUID".into());
        }
        let already_deleted = self.was_deleted(id)?;
        if !already_deleted {
            let count: i64 = self
                .conn
                .query_row("SELECT COUNT(*) FROM deleted_items", [], |r| r.get(0))
                .map_err(db_error)?;
            if count >= MAX_DELETED_TOMBSTONES {
                return Err(
                    "This profile reached its deletion-tombstone capacity; refusing new deletions"
                        .into(),
                );
            }
            // A pinned copy never expires, so neither may the record of its
            // deletion: a device holding the copy would restore it later.
            self.conn
                .execute(
                    "INSERT INTO deleted_items(id,deleted_at,pinned) VALUES(?1,?2,
                        EXISTS(SELECT 1 FROM items WHERE id=?1 AND pinned=1)
                        OR EXISTS(SELECT 1 FROM pin_updates WHERE id=?1 AND json_extract(state,'$.pinned')=1))",
                    params![id, now_ms()],
                )
                .map_err(db_error)?;
        }
        let count = self
            .conn
            .execute("DELETE FROM items WHERE id=?1", [id])
            .map_err(db_error)?;
        self.conn
            .execute("DELETE FROM pin_updates WHERE id=?1", [id])
            .map_err(db_error)?;
        Ok(count > 0)
    }

    /// Retained items with the same content as `wire_content_hash` as
    /// `(id, pinned)`, and the ID of the most recent item in history.
    pub fn same_content(&mut self, wire_content_hash: &str) -> Result<SameContent, String> {
        self.expire()?;
        let tag = keyed_content_tag(&self.key, wire_content_hash);
        let mut statement = self
            .conn
            .prepare("SELECT id,pinned FROM items WHERE content_tag=?1 ORDER BY created_at DESC LIMIT 64")
            .map_err(db_error)?;
        let matches = statement
            .query_map([tag], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
            })
            .map_err(db_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_error)?;
        let newest = self
            .conn
            .query_row(
                "SELECT id FROM items ORDER BY created_at DESC,id DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        Ok((matches, newest))
    }

    pub fn clear_history(&self, include_pinned: bool) -> Result<Vec<String>, String> {
        let tx = self.conn.unchecked_transaction().map_err(db_error)?;
        let ids = {
            let mut statement = tx
                .prepare("SELECT id FROM items WHERE ?1 OR pinned=0")
                .map_err(db_error)?;
            let rows = statement
                .query_map([include_pinned], |row| row.get::<_, String>(0))
                .map_err(db_error)?;
            rows.collect::<Result<Vec<_>, _>>().map_err(db_error)?
        };
        let count: i64 = tx
            .query_row("SELECT COUNT(*) FROM deleted_items", [], |row| row.get(0))
            .map_err(db_error)?;
        if count.saturating_add(ids.len() as i64) > MAX_DELETED_TOMBSTONES {
            return Err("This profile reached its deletion-tombstone capacity".into());
        }
        for id in &ids {
            tx.execute(
                "INSERT INTO deleted_items(id,deleted_at,pinned) VALUES(?1,?2,
                    EXISTS(SELECT 1 FROM items WHERE id=?1 AND pinned=1)
                    OR EXISTS(SELECT 1 FROM pin_updates WHERE id=?1 AND json_extract(state,'$.pinned')=1))
                 ON CONFLICT(id) DO NOTHING",
                params![id, now_ms()],
            )
            .map_err(db_error)?;
            tx.execute("DELETE FROM pin_updates WHERE id=?1", [id])
                .map_err(db_error)?;
        }
        tx.execute("DELETE FROM items WHERE ?1 OR pinned=0", [include_pinned])
            .map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        Ok(ids)
    }

    pub fn deleted_ids(&self) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM deleted_items ORDER BY deleted_at,id")
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(db_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db_error)
    }

    pub fn was_deleted(&self, id: &str) -> Result<bool, String> {
        self.conn
            .query_row("SELECT 1 FROM deleted_items WHERE id=?1", [id], |_| Ok(()))
            .optional()
            .map(|v| v.is_some())
            .map_err(db_error)
    }

    pub fn devices(&self) -> Result<Vec<PeerRecord>, String> {
        let mut stmt = self.conn.prepare("SELECT device_id,device_name,static_public,endpoint,certificate,COALESCE(last_seen,0),revoked_at,owner FROM devices ORDER BY owner DESC,device_name COLLATE NOCASE").map_err(db_error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                    r.get::<_, i64>(7)?,
                ))
            })
            .map_err(db_error)?;
        let mut devices = Vec::new();
        for row in rows {
            let (
                device_id,
                device_name,
                static_public,
                endpoint,
                certificate,
                last_seen,
                revoked_at,
                owner,
            ) = row.map_err(db_error)?;
            devices.push(PeerRecord {
                device_id,
                device_name,
                static_public,
                endpoint,
                certificate: serde_json::from_str(&certificate)
                    .map_err(|e| format!("Stored device certificate is invalid: {e}"))?,
                last_seen,
                revoked: revoked_at.is_some(),
                owner: owner != 0,
            });
        }
        Ok(devices)
    }

    pub fn add_device(&self, peer: &PeerRecord) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(db_error)?;
        upsert_device(&tx, peer)?;
        tx.commit().map_err(db_error)
    }

    pub fn install_mesh(
        &self,
        metadata: &[(&str, &str)],
        peers: &[PeerRecord],
    ) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(db_error)?;
        for (key, value) in metadata {
            tx.execute("INSERT INTO meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, value]).map_err(db_error)?;
        }
        for peer in peers {
            upsert_device(&tx, peer)?;
        }
        tx.commit().map_err(db_error)
    }

    pub fn mark_seen(&self, device_id: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE devices SET last_seen=?2 WHERE device_id=?1",
                params![device_id, now_ms()],
            )
            .map_err(db_error)?;
        Ok(())
    }

    pub fn set_endpoint(&self, device_id: &str, endpoint: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE devices SET endpoint=?1 WHERE device_id=?2 AND revoked=0",
                params![endpoint, device_id],
            )
            .map_err(db_error)?;
        Ok(())
    }

    pub fn revoke(
        &self,
        device_id: &str,
        at: i64,
        epoch: u64,
        signature: &str,
    ) -> Result<bool, String> {
        if uuid::Uuid::parse_str(device_id).is_err() {
            return Err("Device ID must be a valid UUID".into());
        }
        let epoch_i64 =
            i64::try_from(epoch).map_err(|_| "Revocation epoch is out of range".to_string())?;
        if signature.len() > 4096 {
            return Err("Revocation signature is too large".into());
        }
        let tx = self.conn.unchecked_transaction().map_err(db_error)?;
        let existing: Option<(i64, String)> = tx
            .query_row(
                "SELECT epoch,signature FROM revocations WHERE device_id=?1",
                [device_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(db_error)?;
        match existing {
            Some((old_epoch, _)) if epoch_i64 < old_epoch => {
                return Err("Revocation epoch is older than the stored revocation".into());
            }
            Some((old_epoch, old_signature))
                if epoch_i64 == old_epoch && old_signature != signature =>
            {
                return Err("Conflicting revocations use the same epoch".into());
            }
            Some((old_epoch, _)) if epoch_i64 == old_epoch => {}
            Some(_) => {
                tx.execute(
                    "UPDATE revocations SET revoked_at=?2,epoch=?3,signature=?4 WHERE device_id=?1",
                    params![device_id, at, epoch_i64, signature],
                )
                .map_err(db_error)?;
            }
            None => {
                let count: i64 = tx
                    .query_row("SELECT COUNT(*) FROM revocations", [], |r| r.get(0))
                    .map_err(db_error)?;
                if count >= MAX_REVOCATION_TOMBSTONES {
                    return Err("This profile reached its revocation-tombstone capacity; refusing new revocations".into());
                }
                tx.execute("INSERT INTO revocations(device_id,revoked_at,epoch,signature) VALUES(?1,?2,?3,?4)", params![device_id,at,epoch_i64,signature]).map_err(db_error)?;
            }
        }
        let changed = tx.execute("UPDATE devices SET revoked_at=COALESCE(revoked_at,?2) WHERE device_id=?1 AND owner=0 AND revoked_at IS NULL", params![device_id,at]).map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        Ok(changed > 0)
    }

    pub fn revocations(&self) -> Result<Vec<(String, i64, u64, String)>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT device_id,revoked_at,epoch,signature FROM revocations")
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64, r.get(3)?))
            })
            .map_err(db_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db_error)
    }

    pub fn expire(&mut self) -> Result<(), String> {
        self.expire_expired()?;
        self.prune_count(self.setting("max_items", DEFAULT_MAX_ITEMS))?;
        self.prune_storage()?;
        Ok(())
    }

    fn prune(&mut self, max_items: usize) -> Result<(), String> {
        self.expire_expired()?;
        self.prune_count(max_items)?;
        self.prune_storage()
    }

    /// Every clip in the history, whatever a search shows (CB-6).
    pub fn item_count(&self) -> Result<u64, String> {
        self.conn
            .query_row("SELECT COUNT(*) FROM items", [], |r| r.get::<_, i64>(0))
            .map(|n| n.max(0) as u64)
            .map_err(db_error)
    }

    /// Bytes the history occupies: live database pages (the free list is not
    /// counted) plus the write-ahead log. The budget is checked against this.
    pub fn storage_used_bytes(&self) -> Result<u64, String> {
        let pages: i64 = self
            .conn
            .pragma_query_value(None, "page_count", |row| row.get(0))
            .map_err(db_error)?;
        let free: i64 = self
            .conn
            .pragma_query_value(None, "freelist_count", |row| row.get(0))
            .map_err(db_error)?;
        let page_size: i64 = self
            .conn
            .pragma_query_value(None, "page_size", |row| row.get(0))
            .map_err(db_error)?;
        let wal = self
            .conn
            .path()
            .map(|path| {
                let wal = format!("{path}-wal");
                std::fs::metadata(wal).map(|meta| meta.len()).unwrap_or(0)
            })
            .unwrap_or(0);
        Ok((pages - free).max(0) as u64 * page_size.max(0) as u64 + wal)
    }

    /// The user's storage budget in bytes (Settings, default 256 MB).
    pub fn storage_budget_bytes(&self) -> u64 {
        let megabytes: u64 = self.setting("max_storage_mb", DEFAULT_MAX_STORAGE_MB);
        megabytes.clamp(MIN_STORAGE_MB, MAX_STORAGE_MB) * 1024 * 1024
    }

    /// Removes the oldest unpinned clips until the history fits the storage
    /// budget, then shrinks the write-ahead log. Pinned clips are never
    /// removed here, so a history of only pinned clips can exceed the budget.
    fn prune_storage(&mut self) -> Result<(), String> {
        let budget = self.storage_budget_bytes();
        let mut removed = false;
        for _ in 0..8 {
            let used = self.storage_used_bytes()?;
            if used <= budget {
                break;
            }
            let excess = (used - budget) as i64;
            let mut statement = self
                .conn
                .prepare(
                    "SELECT id, length(ciphertext)+length(nonce)+COALESCE((SELECT length(ciphertext) FROM item_previews WHERE id=items.id),0)
                     FROM items WHERE pinned=0 ORDER BY created_at ASC, id ASC",
                )
                .map_err(db_error)?;
            let mut rows = statement.query([]).map_err(db_error)?;
            let mut doomed = Vec::new();
            let mut freed = 0i64;
            while let Some(row) = rows.next().map_err(db_error)? {
                doomed.push(row.get::<_, String>(0).map_err(db_error)?);
                freed += row.get::<_, i64>(1).map_err(db_error)?;
                if freed >= excess {
                    break;
                }
            }
            drop(rows);
            drop(statement);
            if doomed.is_empty() {
                break;
            }
            for id in &doomed {
                self.conn
                    .execute("DELETE FROM items WHERE id=?1", [id])
                    .map_err(db_error)?;
            }
            removed = true;
        }
        if removed {
            self.checkpoint()?;
        }
        Ok(())
    }

    /// Folds the write-ahead log into the database and truncates it.
    pub fn checkpoint(&self) -> Result<(), String> {
        self.conn
            .pragma(None, "wal_checkpoint", "TRUNCATE", |_| Ok(()))
            .map_err(db_error)
    }

    fn expire_expired(&self) -> Result<(), String> {
        let retention: u32 = self.setting("retention_hours", DEFAULT_RETENTION_HOURS);
        let now = now_ms();
        // 0 is Forever: only the storage budget removes unpinned clips.
        let cutoff = if retention == 0 {
            i64::MIN
        } else {
            now.saturating_sub(i64::from(retention) * 60 * 60 * 1000)
        };
        // Retention is this device's own setting: a clip from a device that
        // keeps history for less time (its expires_at) stays here as long as
        // this device keeps history. 720 hours is also the protocol's limit.
        self.conn
            .execute(
                "DELETE FROM items WHERE pinned=0 AND created_at<?1",
                params![cutoff],
            )
            .map_err(db_error)?;
        let tombstone_cutoff = now.saturating_sub(MAX_TOMBSTONE_AGE_MS);
        self.conn.execute("DELETE FROM pin_updates WHERE id NOT IN (SELECT id FROM items) AND CAST(json_extract(state,'$.changed_at') AS INTEGER)<?1", [tombstone_cutoff]).map_err(db_error)?;
        self.conn
            .execute(
                "DELETE FROM deleted_items WHERE deleted_at<?1 AND pinned=0",
                [tombstone_cutoff],
            )
            .map_err(db_error)?;
        self.conn
            .execute(
                "DELETE FROM sync_seen WHERE received_at<?1 AND item_id NOT IN (SELECT id FROM items)",
                [tombstone_cutoff],
            )
            .map_err(db_error)?;
        Ok(())
    }

    fn prune_count(&self, max_items: usize) -> Result<(), String> {
        let max_items = max_items.clamp(1, MAX_RETAINED_ITEMS) as i64;
        self.conn.execute("DELETE FROM items WHERE id IN (SELECT id FROM items ORDER BY pinned DESC,created_at DESC,id DESC LIMIT -1 OFFSET ?1)", [max_items]).map_err(db_error)?;
        Ok(())
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

#[cfg(test)]
pub fn validate_wire_item(item: &WireItem) -> Result<(), String> {
    validate_wire_item_with_pin(item, false)
}

fn validate_wire_item_with_pin(item: &WireItem, pinned: bool) -> Result<(), String> {
    if item.protocol_version != crate::model::PROTOCOL_VERSION {
        return Err("Clipboard item protocol version is not supported".into());
    }
    if item.sender_sequence == 0 {
        return Err("Clipboard item is missing its origin sequence".into());
    }
    if item.sender_sequence > i64::MAX as u64 {
        return Err("Clipboard item origin sequence is out of range".into());
    }
    if uuid::Uuid::parse_str(&item.id).is_err()
        || uuid::Uuid::parse_str(&item.origin_device).is_err()
    {
        return Err("Clipboard item identifiers must be valid UUIDs".into());
    }
    crate::payload::validate_payload(&item.text, &item.kind, &item.representations)?;
    if item.source_name.len() > MAX_SOURCE_NAME_BYTES {
        return Err("Clipboard source name exceeds the 128-byte limit".into());
    }
    if item.created_at < 0 || item.expires_at < 0 {
        return Err("Clipboard item timestamps cannot be negative".into());
    }
    if item.created_at > now_ms().saturating_add(MAX_FUTURE_CLOCK_SKEW_MS) {
        return Err("Clipboard item creation time is too far in the future".into());
    }
    if item.expires_at <= item.created_at
        || item.expires_at.saturating_sub(item.created_at) > MAX_ITEM_LIFETIME_MS
    {
        return Err("Clipboard item expiry must be within 30 days of its creation time".into());
    }
    if !pinned && item.expires_at <= now_ms() {
        return Err("Clipboard item has expired".into());
    }
    if crate::payload::content_hash(&item.text, &item.representations) != item.content_hash {
        return Err("Clipboard content hash did not match".into());
    }
    Ok(())
}

fn item_aad(item: &WireItem, content_tag: &str) -> Vec<u8> {
    item_aad_v3(
        item.protocol_version,
        item.sender_sequence,
        &item.id,
        &item.origin_device,
        &item.source_name,
        item.created_at,
        item.expires_at,
        &item.kind,
        content_tag,
    )
}

#[allow(clippy::too_many_arguments)] // AAD binds these exact stored columns and migration versions.
fn item_aad_for_row(
    aad_version: i64,
    protocol_version: u16,
    sender_sequence: u64,
    id: &str,
    origin_device: &str,
    source_name: &str,
    created_at: i64,
    expires_at: i64,
    kind: &str,
    content_tag: &str,
) -> Result<Vec<u8>, String> {
    match aad_version {
        AAD_VERSION | RICH_AAD_VERSION => {
            let mut aad = item_aad_v3(
                protocol_version,
                sender_sequence,
                id,
                origin_device,
                source_name,
                created_at,
                expires_at,
                kind,
                content_tag,
            );
            if aad_version == RICH_AAD_VERSION {
                aad.extend_from_slice(b":representations:v1");
            }
            Ok(aad)
        }
        _ => Err("Stored clipboard authentication metadata version is unsupported".into()),
    }
}

#[allow(clippy::too_many_arguments)] // AAD binds these exact stored columns and migration versions.
fn legacy_item_aad(
    protocol_version: u16,
    id: &str,
    origin_device: &str,
    source_name: &str,
    created_at: i64,
    expires_at: i64,
    kind: &str,
    content_hash: &str,
) -> Vec<u8> {
    format!(
        "{}:{}:{}:{}:{}:{}:{}:{}",
        protocol_version,
        id,
        origin_device,
        source_name,
        created_at,
        expires_at,
        kind,
        content_hash
    )
    .into_bytes()
}

#[allow(clippy::too_many_arguments)] // AAD binds these exact stored columns and migration versions.
fn item_aad_v2(
    protocol_version: u16,
    sender_sequence: u64,
    id: &str,
    origin_device: &str,
    source_name: &str,
    created_at: i64,
    expires_at: i64,
    kind: &str,
    content_hash: &str,
) -> Vec<u8> {
    let mut aad = b"arcade-clipboard/item-aad/v2\0".to_vec();
    append_aad_field(&mut aad, &protocol_version.to_be_bytes());
    append_aad_field(&mut aad, &sender_sequence.to_be_bytes());
    append_aad_field(&mut aad, id.as_bytes());
    append_aad_field(&mut aad, origin_device.as_bytes());
    append_aad_field(&mut aad, source_name.as_bytes());
    append_aad_field(&mut aad, &created_at.to_be_bytes());
    append_aad_field(&mut aad, &expires_at.to_be_bytes());
    append_aad_field(&mut aad, kind.as_bytes());
    append_aad_field(&mut aad, content_hash.as_bytes());
    aad
}

#[allow(clippy::too_many_arguments)] // AAD binds these exact stored columns and migration versions.
fn item_aad_v3(
    protocol_version: u16,
    sender_sequence: u64,
    id: &str,
    origin_device: &str,
    source_name: &str,
    created_at: i64,
    expires_at: i64,
    kind: &str,
    content_tag: &str,
) -> Vec<u8> {
    let mut aad = b"arcade-clipboard/item-aad/v3\0".to_vec();
    append_aad_field(&mut aad, &protocol_version.to_be_bytes());
    append_aad_field(&mut aad, &sender_sequence.to_be_bytes());
    append_aad_field(&mut aad, id.as_bytes());
    append_aad_field(&mut aad, origin_device.as_bytes());
    append_aad_field(&mut aad, source_name.as_bytes());
    append_aad_field(&mut aad, &created_at.to_be_bytes());
    append_aad_field(&mut aad, &expires_at.to_be_bytes());
    append_aad_field(&mut aad, kind.as_bytes());
    append_aad_field(&mut aad, content_tag.as_bytes());
    aad
}

fn keyed_content_tag(key: &[u8; 32], wire_content_hash: &str) -> String {
    let mut input = b"arcade-clipboard/local-content-tag/v1\0".to_vec();
    input.extend_from_slice(wire_content_hash.as_bytes());
    blake3::keyed_hash(key, &input).to_hex().to_string()
}

fn append_aad_field(aad: &mut Vec<u8>, field: &[u8]) {
    aad.extend_from_slice(&(field.len() as u64).to_be_bytes());
    aad.extend_from_slice(field);
}

fn checked_nonce(nonce: &[u8]) -> Result<&XNonce, String> {
    <&XNonce>::try_from(nonce).map_err(|_| "Stored clipboard encryption nonce is malformed".into())
}

fn migrate_aad_v1_to_v2(conn: &mut Connection, key: &[u8; 32]) -> Result<(), String> {
    let tx = conn.transaction().map_err(db_error)?;
    tx.execute_batch("ALTER TABLE items ADD COLUMN aad_version INTEGER NOT NULL DEFAULT 1;")
        .map_err(db_error)?;
    let records = {
        let mut stmt = tx.prepare("SELECT protocol_version,sender_sequence,id,origin_device,source_name,created_at,expires_at,kind,content_hash,nonce,ciphertext FROM items").map_err(db_error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, u16>(0)?,
                    r.get::<_, u64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, Vec<u8>>(9)?,
                    r.get::<_, Vec<u8>>(10)?,
                ))
            })
            .map_err(db_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db_error)?
    };
    let cipher = XChaCha20Poly1305::new(key.into());
    for (
        protocol_version,
        sender_sequence,
        id,
        origin_device,
        source_name,
        created_at,
        expires_at,
        kind,
        content_hash,
        nonce,
        ciphertext,
    ) in records
    {
        let nonce_value = checked_nonce(&nonce)?;
        let old_aad = legacy_item_aad(
            protocol_version,
            &id,
            &origin_device,
            &source_name,
            created_at,
            expires_at,
            &kind,
            &content_hash,
        );
        let plaintext = cipher
            .decrypt(
                nonce_value,
                Payload {
                    msg: &ciphertext,
                    aad: &old_aad,
                },
            )
            .map_err(|_| {
                "Local history database failed authentication during migration".to_string()
            })?;
        let mut new_nonce = [0u8; 24];
        OsRng.fill_bytes(&mut new_nonce);
        if blake3::hash(&plaintext).to_hex().as_str() != content_hash {
            return Err("Local history content hash failed validation during migration".into());
        }
        let new_aad = item_aad_v2(
            protocol_version,
            sender_sequence,
            &id,
            &origin_device,
            &source_name,
            created_at,
            expires_at,
            &kind,
            &content_hash,
        );
        let new_ciphertext = cipher
            .encrypt(
                &XNonce::from(new_nonce),
                Payload {
                    msg: &plaintext,
                    aad: &new_aad,
                },
            )
            .map_err(|_| "Could not re-encrypt local history during migration".to_string())?;
        tx.execute(
            "UPDATE items SET nonce=?2,ciphertext=?3,aad_version=2 WHERE id=?1",
            params![id, new_nonce.as_slice(), new_ciphertext],
        )
        .map_err(db_error)?;
    }
    tx.pragma_update(None, "user_version", 2)
        .map_err(db_error)?;
    tx.commit().map_err(db_error)?;
    Ok(())
}

fn migrate_hashes_v2_to_v3(conn: &mut Connection, key: &[u8; 32]) -> Result<(), String> {
    let tx = conn.transaction().map_err(db_error)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS sync_seen (
            item_id TEXT PRIMARY KEY NOT NULL,
            content_hash TEXT NOT NULL,
            received_at INTEGER NOT NULL
        );",
    )
    .map_err(db_error)?;
    let rows = {
        let mut stmt = tx.prepare("SELECT protocol_version,sender_sequence,id,origin_device,source_name,created_at,expires_at,kind,content_hash,nonce,ciphertext FROM items ORDER BY id").map_err(db_error)?;
        let mapped = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, u16>(0)?,
                    r.get::<_, u64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, Vec<u8>>(9)?,
                    r.get::<_, Vec<u8>>(10)?,
                ))
            })
            .map_err(db_error)?;
        mapped.collect::<Result<Vec<_>, _>>().map_err(db_error)?
    };
    let seen_hashes = {
        let mut stmt = tx
            .prepare("SELECT item_id,content_hash FROM sync_seen ORDER BY item_id")
            .map_err(db_error)?;
        let mapped = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(db_error)?;
        mapped.collect::<Result<Vec<_>, _>>().map_err(db_error)?
    };
    let cipher = XChaCha20Poly1305::new(key.into());
    for (
        protocol_version,
        sender_sequence,
        id,
        origin_device,
        source_name,
        created_at,
        expires_at,
        kind,
        wire_hash,
        nonce,
        ciphertext,
    ) in rows
    {
        let nonce_value = checked_nonce(&nonce)?;
        let old_aad = item_aad_v2(
            protocol_version,
            sender_sequence,
            &id,
            &origin_device,
            &source_name,
            created_at,
            expires_at,
            &kind,
            &wire_hash,
        );
        let plaintext = cipher
            .decrypt(
                nonce_value,
                Payload {
                    msg: &ciphertext,
                    aad: &old_aad,
                },
            )
            .map_err(|_| {
                "Local history database failed authentication during hash privacy migration"
                    .to_string()
            })?;
        let plaintext_hash = blake3::hash(&plaintext).to_hex().to_string();
        if plaintext_hash != wire_hash {
            return Err("Local history content hash failed validation during migration".into());
        }
        let content_tag = keyed_content_tag(key, &wire_hash);
        let mut new_nonce = [0u8; 24];
        OsRng.fill_bytes(&mut new_nonce);
        let new_aad = item_aad_v3(
            protocol_version,
            sender_sequence,
            &id,
            &origin_device,
            &source_name,
            created_at,
            expires_at,
            &kind,
            &content_tag,
        );
        let new_ciphertext = cipher
            .encrypt(
                &XNonce::from(new_nonce),
                Payload {
                    msg: &plaintext,
                    aad: &new_aad,
                },
            )
            .map_err(|_| {
                "Could not re-encrypt local history during hash privacy migration".to_string()
            })?;
        tx.execute(
            "UPDATE items SET content_hash=?2,nonce=?3,ciphertext=?4,aad_version=3 WHERE id=?1",
            params![id, content_tag, new_nonce.as_slice(), new_ciphertext],
        )
        .map_err(db_error)?;
    }
    for (item_id, wire_hash) in seen_hashes {
        let content_tag = keyed_content_tag(key, &wire_hash);
        tx.execute(
            "UPDATE sync_seen SET content_hash=?2 WHERE item_id=?1",
            params![item_id, content_tag],
        )
        .map_err(db_error)?;
    }
    tx.execute_batch(
        "ALTER TABLE items RENAME COLUMN content_hash TO content_tag;
                      ALTER TABLE sync_seen RENAME COLUMN content_hash TO content_tag;",
    )
    .map_err(db_error)?;
    tx.execute(
        "INSERT OR REPLACE INTO meta(key,value) VALUES(?1,'pending')",
        [HASH_PRIVACY_SCRUB_MARKER],
    )
    .map_err(db_error)?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)
        .map_err(db_error)?;
    tx.commit().map_err(db_error)?;
    Ok(())
}

fn create_schema_v3(tx: &rusqlite::Transaction<'_>) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
         CREATE TABLE items (
            id TEXT PRIMARY KEY NOT NULL,
            origin_device TEXT NOT NULL,
            protocol_version INTEGER NOT NULL DEFAULT 1,
            sender_sequence INTEGER NOT NULL DEFAULT 0,
            source_name TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            kind TEXT NOT NULL,
            content_tag TEXT NOT NULL,
            nonce BLOB NOT NULL,
            ciphertext BLOB NOT NULL,
            pinned INTEGER NOT NULL DEFAULT 0,
            aad_version INTEGER NOT NULL DEFAULT 3
         );
         CREATE INDEX items_created_idx ON items(created_at DESC);
         CREATE TABLE deleted_items (id TEXT PRIMARY KEY NOT NULL, deleted_at INTEGER NOT NULL, pinned INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE devices (
            device_id TEXT PRIMARY KEY NOT NULL,
            device_name TEXT NOT NULL,
            static_public BLOB NOT NULL,
            endpoint TEXT NOT NULL,
            certificate TEXT NOT NULL,
            owner INTEGER NOT NULL DEFAULT 0,
            revoked_at INTEGER,
            last_seen INTEGER
         );
         CREATE TABLE revocations (
            device_id TEXT PRIMARY KEY NOT NULL,
            revoked_at INTEGER NOT NULL,
            epoch INTEGER NOT NULL,
            signature TEXT NOT NULL
         );
         CREATE TABLE sync_seen (item_id TEXT PRIMARY KEY NOT NULL, content_tag TEXT NOT NULL, received_at INTEGER NOT NULL);
         CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
         INSERT INTO settings(key,value) VALUES ('paused','false'),('retention_hours','0'),('max_items','10000'),('max_storage_mb','256');"
    ).map_err(db_error)?;
    Ok(())
}

fn ensure_support_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS pin_updates(id TEXT PRIMARY KEY NOT NULL,state TEXT NOT NULL); CREATE TABLE IF NOT EXISTS item_previews(id TEXT PRIMARY KEY NOT NULL REFERENCES items(id) ON DELETE CASCADE,nonce BLOB NOT NULL,ciphertext BLOB NOT NULL)").map_err(db_error)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS items_created_idx ON items(created_at DESC);
         CREATE TABLE IF NOT EXISTS deleted_items (id TEXT PRIMARY KEY NOT NULL, deleted_at INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS devices (
            device_id TEXT PRIMARY KEY NOT NULL, device_name TEXT NOT NULL, static_public BLOB NOT NULL,
            endpoint TEXT NOT NULL, certificate TEXT NOT NULL, owner INTEGER NOT NULL DEFAULT 0,
            revoked_at INTEGER, last_seen INTEGER
         );
         CREATE TABLE IF NOT EXISTS revocations (
            device_id TEXT PRIMARY KEY NOT NULL, revoked_at INTEGER NOT NULL, epoch INTEGER NOT NULL, signature TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS sync_seen (item_id TEXT PRIMARY KEY NOT NULL, content_tag TEXT NOT NULL, received_at INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
         INSERT OR IGNORE INTO settings(key,value) VALUES ('paused','false'),('retention_hours','0'),('max_items','10000'),('max_storage_mb','256');"
    ).map_err(db_error)?;
    if !column_exists(conn, "deleted_items", "pinned")? {
        conn.execute_batch(
            "ALTER TABLE deleted_items ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
        )
        .map_err(db_error)?;
    }
    // The 0.3 defaults (keep 1 day, 500 items) were stored as if chosen. Only
    // the untouched item-count default moves; the user's retention is kept.
    if conn
        .query_row(
            "SELECT 1 FROM meta WHERE key='retention_v1'",
            [],
            |_| Ok(()),
        )
        .optional()
        .map_err(db_error)?
        .is_none()
    {
        conn.execute_batch(
            "UPDATE settings SET value='10000' WHERE key='max_items' AND value='500';
             INSERT INTO meta(key,value) VALUES ('retention_v1','1');",
        )
        .map_err(db_error)?;
    }
    // Count pruning keeps pinned items first, then the newest: an index in
    // that order avoids sorting the whole history on every capture and refresh.
    conn.execute_batch("CREATE INDEX IF NOT EXISTS items_retention_idx ON items(pinned DESC, created_at DESC, id DESC)")
        .map_err(db_error)?;
    Ok(())
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool, String> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [table],
        |row| row.get(0),
    )
    .map_err(db_error)
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(db_error)?;
    let columns = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(db_error)?;
    for existing in columns {
        if existing.map_err(db_error)? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

fn compact_after_hash_migration(conn: &Connection) -> Result<(), String> {
    conn.execute_batch("VACUUM;").map_err(db_error)?;
    let mut busy = 0;
    conn.pragma(None, "wal_checkpoint", "TRUNCATE", |row| {
        busy = row.get(0)?;
        Ok(())
    })
    .map_err(db_error)?;
    if busy != 0 {
        return Err(
            "Could not securely finish the local history migration while the database was busy"
                .into(),
        );
    }
    Ok(())
}

fn hash_privacy_scrub_pending(conn: &Connection) -> Result<bool, String> {
    if !table_exists(conn, "meta")? {
        return Ok(false);
    }
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM meta WHERE key=?1 AND value='pending')",
        [HASH_PRIVACY_SCRUB_MARKER],
        |row| row.get(0),
    )
    .map_err(db_error)
}

/// The list shows one line of each clip; the full text is in `text`
/// already, so the preview needn't repeat all of it.
const PREVIEW_CHARS: usize = 500;

fn short_preview(preview: &str) -> String {
    match preview.char_indices().nth(PREVIEW_CHARS) {
        Some((end, _)) => preview[..end].to_owned(),
        None => preview.to_owned(),
    }
}

/// `haystack` contains `needle` (already lowercase), ignoring case, without
/// lowercasing a copy of the haystack when the needle is ASCII.
fn contains_folded(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if !needle.is_ascii() {
        return haystack.to_lowercase().contains(needle);
    }
    let needle = needle.as_bytes();
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

fn history_preview(item: &WireItem) -> Result<HistoryItem, String> {
    let representations = crate::payload::representation_info(&item.representations)?;
    let size = item.text.len()
        + representations
            .iter()
            .map(|representation| representation.size)
            .sum::<usize>();
    Ok(HistoryItem {
        id: item.id.clone(),
        origin_device: item.origin_device.clone(),
        source_name: item.source_name.clone(),
        created_at: item.created_at,
        expires_at: item.expires_at,
        text: item.text.clone(),
        preview: if item.text.trim().is_empty() {
            item.representations
                .iter()
                .filter_map(|representation| representation.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            short_preview(&item.text)
        },
        kind: item.kind.clone(),
        pinned: false,
        size,
        representations,
    })
}

fn upsert_device(tx: &rusqlite::Transaction<'_>, peer: &PeerRecord) -> Result<(), String> {
    if uuid::Uuid::parse_str(&peer.device_id).is_err() {
        return Err("Device ID must be a valid UUID".into());
    }
    if peer.revoked {
        return Err("A revoked device cannot be added again".into());
    }
    let revoked: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM revocations WHERE device_id=?1) OR EXISTS(SELECT 1 FROM devices WHERE device_id=?1 AND revoked_at IS NOT NULL)", [&peer.device_id], |row| row.get(0)).map_err(db_error)?;
    if revoked {
        return Err("A revoked device cannot be added again".into());
    }
    tx.execute("INSERT INTO devices(device_id,device_name,static_public,endpoint,certificate,owner,last_seen,revoked_at) VALUES(?1,?2,?3,?4,?5,?6,?7,NULL) ON CONFLICT(device_id) DO UPDATE SET device_name=excluded.device_name,static_public=excluded.static_public,endpoint=excluded.endpoint,certificate=excluded.certificate,last_seen=excluded.last_seen WHERE devices.revoked_at IS NULL", params![peer.device_id,peer.device_name,peer.static_public,peer.endpoint,serde_json::to_string(&peer.certificate).map_err(|_| "Device certificate could not be encoded".to_string())?,peer.owner as i32,peer.last_seen]).map_err(db_error)?;
    Ok(())
}

fn db_error(error: rusqlite::Error) -> String {
    format!("Local history database error: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A history item sealed by 1.0.0 (chacha20poly1305 0.10.1) opens with this version's library, and sealing gives
    /// the same bytes, so an upgraded database reads as before.
    #[test]
    fn a_1_0_0_sealed_item_opens_and_seals_the_same() {
        let hex = "59d413b5548717c0fe193b7c7fb6b0c31e33cc080ee267296cc3a33cc07e666aa0d426ce17e37c769ce00233abc63a82cab436";
        let sealed: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        let cipher = XChaCha20Poly1305::new((&[0x33u8; 32]).into());
        let (msg, aad) = (
            &b"Arcade Clipboard 1.0.0 history item"[..],
            &b"arcade:aad:v3"[..],
        );
        let nonce = checked_nonce(&[0x44u8; 24]).unwrap();
        assert_eq!(
            cipher
                .decrypt(nonce, Payload { msg: &sealed, aad })
                .unwrap(),
            msg
        );
        assert_eq!(
            cipher
                .encrypt(&XNonce::from([0x44u8; 24]), Payload { msg, aad })
                .unwrap(),
            sealed
        );
        assert!(checked_nonce(&[0u8; 23]).is_err());
    }
    use crate::model::MAX_TEXT_BYTES;
    use crate::model::{MemberCertificate, SignedMemberCertificate};
    use tempfile::tempdir;

    const HOUR: i64 = 60 * 60 * 1000;

    fn sample() -> WireItem {
        sample_text("secret clipboard")
    }

    fn sample_text(text: &str) -> WireItem {
        sample_text_at(text, now_ms())
    }

    fn big_text(seed: &str, bytes: usize) -> String {
        let mut text = String::with_capacity(bytes + 64);
        let mut n = 0u64;
        while text.len() < bytes {
            text.push_str(&blake3::hash(format!("{seed}{n}").as_bytes()).to_hex());
            n += 1;
        }
        text
    }

    fn sample_text_at(text: &str, created_at: i64) -> WireItem {
        let text = text.to_string();
        WireItem {
            protocol_version: 1,
            id: uuid::Uuid::new_v4().to_string(),
            origin_device: uuid::Uuid::new_v4().to_string(),
            sender_sequence: 1,
            source_name: "Desktop".into(),
            created_at,
            expires_at: created_at + 24 * 60 * 60 * 1000,
            kind: "text".into(),
            content_hash: blake3::hash(text.as_bytes()).to_hex().to_string(),
            representations: Vec::new(),
            origin_signature: String::new(),
            text,
        }
    }

    #[test]
    fn local_history_is_encrypted_and_searchable() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("history.sqlite");
        let mut store = Store::open(&path, [7; 32]).unwrap();
        let item = sample();
        assert!(store.capture(&item, DEFAULT_MAX_ITEMS).unwrap());
        assert!(!store.capture(&item, DEFAULT_MAX_ITEMS).unwrap());
        let history = store.history(Some("clipboard"), 20).unwrap();
        assert_eq!(history[0].text, "secret clipboard");
        assert_eq!(history[0].expires_at, item.expires_at);
        let local_tag: String = store
            .conn
            .query_row(
                "SELECT content_tag FROM items WHERE id=?1",
                [&item.id],
                |r| r.get(0),
            )
            .unwrap();
        let seen_tag: String = store
            .conn
            .query_row(
                "SELECT content_tag FROM sync_seen WHERE item_id=?1",
                [&item.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(local_tag, keyed_content_tag(&[7; 32], &item.content_hash));
        assert_eq!(seen_tag, local_tag);
        assert_ne!(local_tag, item.content_hash);
        drop(store);
        let bytes = std::fs::read(path).unwrap();
        assert!(!bytes
            .windows(b"secret clipboard".len())
            .any(|w| w == b"secret clipboard"));
        assert!(!bytes
            .windows(item.content_hash.len())
            .any(|w| w == item.content_hash.as_bytes()));
    }

    #[test]
    fn rejects_wrong_hash_and_oversized_text() {
        let mut item = sample();
        item.content_hash = "0".repeat(64);
        assert!(validate_wire_item(&item).is_err());
        item.content_hash = blake3::hash(item.text.as_bytes()).to_hex().to_string();
        item.text = "x".repeat(MAX_TEXT_BYTES + 1);
        assert!(validate_wire_item(&item).is_err());
    }

    #[test]
    fn history_preserves_whitespace_and_filters_before_applying_limit() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.sqlite"), [4; 32]).unwrap();
        let now = now_ms();
        let older_match = sample_text_at("  a target\nline with spaces  ", now - 10_000);
        let newer_miss = sample_text_at("newest unrelated", now - 1_000);
        store.capture(&older_match, 10).unwrap();
        store.capture(&newer_miss, 10).unwrap();

        let found = store.history(Some("target"), 1).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, older_match.id);
        assert_eq!(found[0].text, "  a target\nline with spaces  ");
        assert_eq!(found[0].expires_at, older_match.expires_at);
    }

    #[test]
    fn history_limit_counts_pinned_items_and_never_exceeds_requested_bound() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.sqlite"), [5; 32]).unwrap();
        let pinned = sample_text("keep this pinned");
        let newer = sample_text("newer but unpinned");
        assert!(store.capture(&pinned, 1).unwrap());
        assert!(store.set_pinned(&pinned.id, true).unwrap());
        assert!(store.capture(&newer, 1).unwrap());
        let count: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
        let history = store.history(None, 20).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].id, pinned.id);
        assert!(history[0].pinned);
    }

    #[test]
    fn replay_deduplication_survives_pruning_and_deletion() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.sqlite"), [6; 32]).unwrap();
        let first = sample_text("first item");
        assert!(store.capture(&first, 1).unwrap());
        let mut second = sample_text("second item");
        second.created_at = first.created_at + 1;
        second.expires_at = second.created_at + 24 * 60 * 60 * 1000;
        assert!(store.capture(&second, 1).unwrap());
        assert!(store.item(&first.id).unwrap().is_none());
        assert!(!store.capture(&first, 1).unwrap());

        let mut conflicting = first.clone();
        conflicting.text = "different content".into();
        conflicting.content_hash = blake3::hash(conflicting.text.as_bytes())
            .to_hex()
            .to_string();
        assert!(store
            .capture(&conflicting, 1)
            .unwrap_err()
            .contains("replayed with different content"));

        assert!(store.delete_item(&second.id).unwrap());
        assert!(!store.capture(&second, 1).unwrap());
        assert!(store.was_deleted(&second.id).unwrap());
    }

    #[test]
    fn authenticated_metadata_and_nonce_are_checked_before_returning_history() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.sqlite"), [8; 32]).unwrap();
        let item = sample();
        store.capture(&item, 10).unwrap();
        store
            .conn
            .execute(
                "UPDATE items SET source_name='Tampered' WHERE id=?1",
                [&item.id],
            )
            .unwrap();
        assert!(store.item(&item.id).unwrap_err().contains("authentication"));

        let second = sample();
        store.capture(&second, 10).unwrap();
        store
            .conn
            .execute(
                "UPDATE items SET nonce=?2 WHERE id=?1",
                params![second.id, vec![0u8; 23]],
            )
            .unwrap();
        assert!(store
            .item(&second.id)
            .unwrap_err()
            .contains("nonce is malformed"));
    }

    #[test]
    fn a_far_future_pin_revision_cannot_exhaust_the_pin_clock() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.sqlite"), [14; 32]).unwrap();
        let (first, second) = (sample(), sample());
        store.capture(&first, 10).unwrap();
        store.capture(&second, 10).unwrap();
        let actor = uuid::Uuid::new_v4().to_string();
        assert!(store
            .apply_pin(&pin_update(&first, &actor, i64::MAX as u64, true))
            .is_err());
        // Ordinary updates and local pins keep working.
        assert!(store
            .apply_pin(&pin_update(&first, &actor, 5, true))
            .unwrap());
        assert_eq!(store.next_pin_revision().unwrap(), 6);
        assert!(store
            .apply_pin(&pin_update(&second, &actor, 6, true))
            .unwrap());
    }

    #[test]
    fn a_newer_search_stops_an_older_one_and_previews_stay_short() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.sqlite"), [15; 32]).unwrap();
        for i in 0..200 {
            store
                .capture(&sample_text(&format!("clip {i} {}", "y".repeat(2000))), 500)
                .unwrap();
        }
        // Stopped at the first check: nothing past the first 64 rows is read.
        let calls = std::cell::Cell::new(0);
        let stopped = store
            .history_until(Some("no such text"), 50, &|| {
                calls.set(calls.get() + 1);
                true
            })
            .unwrap();
        assert!(stopped.is_empty() && calls.get() == 1);
        let page = store.history(Some("CLIP 1"), 5).unwrap();
        assert_eq!(page.len(), 5);
        assert!(page
            .iter()
            .all(|item| item.preview.chars().count() == PREVIEW_CHARS && item.text.len() > 2000));
    }

    #[test]
    fn a_new_history_keeps_clips_forever_within_256_mb() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.sqlite"), [14; 32]).unwrap();
        assert_eq!(store.setting("retention_hours", 99u32), 0);
        assert_eq!(store.storage_budget_bytes(), 256 * 1024 * 1024);
        // Captured fresh, then a year passes (a clip cannot arrive already expired).
        let ancient = sample_text("a year old");
        store.capture(&ancient, 10).unwrap();
        store
            .conn
            .execute(
                "UPDATE items SET created_at=?1 WHERE id=?2",
                params![now_ms() - 365 * 24 * HOUR, ancient.id],
            )
            .unwrap();
        store.expire().unwrap();
        // The row is still there (created_at is authenticated, so the aged
        // copy is checked in SQL rather than read back).
        let kept: i64 = store
            .conn
            .query_row(
                "SELECT COUNT(*) FROM items WHERE id=?1",
                [&ancient.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, 1);
    }

    #[test]
    fn an_existing_one_day_setting_is_kept_and_the_old_item_cap_is_lifted() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("history.sqlite");
        {
            let store = Store::open(&path, [15; 32]).unwrap();
            store.set_setting("retention_hours", "24").unwrap();
            store.set_setting("max_items", "500").unwrap();
            store
                .conn
                .execute("DELETE FROM meta WHERE key='retention_v1'", [])
                .unwrap();
        }
        let store = Store::open(&path, [15; 32]).unwrap();
        assert_eq!(store.setting("retention_hours", 0u32), 24);
        assert_eq!(store.setting("max_items", 0usize), 10_000);
    }

    /// A 512 KiB file clip (text is capped at 32 KiB, so size comes from a file).
    fn as_big_file(item: &mut WireItem, seed: &str) {
        use base64::{engine::general_purpose::STANDARD, Engine};
        item.kind = "file".into();
        item.representations = vec![crate::payload::Representation {
            mime_type: "application/octet-stream".into(),
            name: Some(format!("{seed}.bin")),
            data_base64: STANDARD.encode(big_text(seed, 512 * 1024)),
        }];
        item.content_hash = crate::payload::content_hash(&item.text, &item.representations);
    }

    #[test]
    fn the_budget_removes_the_oldest_unpinned_clips_and_never_pinned_ones() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.sqlite"), [16; 32]).unwrap();
        store.set_setting("max_storage_mb", "16").unwrap();
        let mut pinned = sample_text_at("pinned and oldest", now_ms() - 100 * HOUR);
        pinned.expires_at = pinned.created_at + 29 * 24 * HOUR;
        as_big_file(&mut pinned, "pinned");
        store.capture(&pinned, 10_000).unwrap();
        store.set_pinned(&pinned.id, true).unwrap();
        let mut ids = Vec::new();
        for n in 0..60 {
            let mut item = sample_text_at(&format!("clip {n}"), now_ms() - (60 - n) * HOUR);
            item.expires_at = item.created_at + 29 * 24 * HOUR;
            as_big_file(&mut item, &format!("clip {n}"));
            ids.push(item.id.clone());
            store.capture(&item, 10_000).unwrap();
        }
        let used = store.storage_used_bytes().unwrap();
        assert!(used <= 16 * 1024 * 1024, "used {used} bytes");
        assert!(store.item(&pinned.id).unwrap().is_some(), "pinned kept");
        assert!(store.item(&ids[0]).unwrap().is_none(), "oldest removed");
        assert!(store.item(&ids[59]).unwrap().is_some(), "newest kept");
        let wal = dir.path().join("history.sqlite-wal");
        assert!(std::fs::metadata(wal).map(|m| m.len()).unwrap_or(0) <= 4 * 1024 * 1024);
    }

    #[test]
    fn retention_is_this_devices_own() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.sqlite"), [13; 32]).unwrap();
        store.set_setting("retention_hours", "168").unwrap();
        // From a device that keeps history for 1 hour, received 2 hours ago.
        let mut short = sample_text_at("short-lived elsewhere", now_ms() - 2 * HOUR);
        short.expires_at = short.created_at + 3 * HOUR;
        store.capture(&short, 10).unwrap();
        store
            .conn
            .execute(
                "UPDATE items SET expires_at=?2 WHERE id=?1",
                params![short.id, now_ms() - HOUR],
            )
            .unwrap();
        let old = sample_text_at("older than a week", now_ms() - 169 * HOUR);
        let mut old = old;
        old.expires_at = now_ms() + HOUR;
        store.capture(&old, 10).unwrap();
        store.expire().unwrap();
        let ids: Vec<String> = store
            .conn
            .prepare("SELECT id FROM items")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(ids, vec![short.id]);
    }

    #[test]
    fn a_deleted_pinned_item_stays_deleted_after_tombstone_expiry() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.sqlite"), [12; 32]).unwrap();
        let (pinned, plain) = (sample(), sample());
        store.capture(&pinned, 10).unwrap();
        store.capture(&plain, 10).unwrap();
        store
            .conn
            .execute("UPDATE items SET pinned=1 WHERE id=?1", [&pinned.id])
            .unwrap();
        assert!(store.delete_item(&pinned.id).unwrap());
        assert!(store.delete_item(&plain.id).unwrap());
        // Both records age past the expiry another device's copy outlives
        // only when it is pinned.
        let old_at = now_ms() - MAX_TOMBSTONE_AGE_MS - 1;
        store
            .conn
            .execute("UPDATE deleted_items SET deleted_at=?1", [old_at])
            .unwrap();
        store.expire().unwrap();
        assert!(store.was_deleted(&pinned.id).unwrap());
        assert!(!store.was_deleted(&plain.id).unwrap());
    }

    #[test]
    fn expired_tombstones_are_pruned_but_recent_replay_state_survives() {
        let dir = tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("history.sqlite"), [11; 32]).unwrap();
        let old_id = uuid::Uuid::new_v4().to_string();
        let recent_id = uuid::Uuid::new_v4().to_string();
        let old_at = now_ms() - MAX_TOMBSTONE_AGE_MS - 1;
        let recent_at = now_ms();
        store
            .conn
            .execute(
                "INSERT INTO sync_seen(item_id,content_tag,received_at) VALUES(?1,'old-tag',?2)",
                params![old_id, old_at],
            )
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO sync_seen(item_id,content_tag,received_at) VALUES(?1,'recent-tag',?2)",
                params![recent_id, recent_at],
            )
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO deleted_items(id,deleted_at) VALUES(?1,?2)",
                params![old_id, old_at],
            )
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO deleted_items(id,deleted_at) VALUES(?1,?2)",
                params![recent_id, recent_at],
            )
            .unwrap();

        store.expire().unwrap();
        assert!(!store.was_deleted(&old_id).unwrap());
        assert!(store.was_deleted(&recent_id).unwrap());
        let seen_count: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM sync_seen", [], |row| row.get(0))
            .unwrap();
        assert_eq!(seen_count, 1);
    }

    #[test]
    fn interrupted_hash_scrub_is_retried_on_next_open() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("history.sqlite");
        let key = [12; 32];
        let store = Store::open(&path, key).unwrap();
        store
            .set_meta(HASH_PRIVACY_SCRUB_MARKER, "pending")
            .unwrap();
        drop(store);

        let blocker = Connection::open(&path).unwrap();
        blocker
            .execute_batch("BEGIN; SELECT value FROM meta;")
            .unwrap();
        let first_open = Store::open(&path, key);
        assert!(first_open.is_err());
        assert!(hash_privacy_scrub_pending(&blocker).unwrap());
        blocker.execute_batch("ROLLBACK;").unwrap();
        drop(blocker);

        let store = Store::open(&path, key).unwrap();
        assert!(!hash_privacy_scrub_pending(&store.conn).unwrap());
    }

    #[test]
    fn v1_database_migrates_encryption_and_keyed_replay_tags_atomically() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("history.sqlite");
        let key = [9; 32];
        let item = sample_text("migration keeps exact whitespace  \n");
        let orphan_id = uuid::Uuid::new_v4().to_string();
        let orphan_hash = blake3::hash(b"already pruned").to_hex().to_string();
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE items (
                    id TEXT PRIMARY KEY NOT NULL, origin_device TEXT NOT NULL, protocol_version INTEGER NOT NULL DEFAULT 1,
                    sender_sequence INTEGER NOT NULL DEFAULT 0, source_name TEXT NOT NULL, created_at INTEGER NOT NULL,
                    expires_at INTEGER NOT NULL, kind TEXT NOT NULL, content_hash TEXT NOT NULL, nonce BLOB NOT NULL,
                    ciphertext BLOB NOT NULL, pinned INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE sync_seen (item_id TEXT PRIMARY KEY NOT NULL,content_hash TEXT NOT NULL,received_at INTEGER NOT NULL);
                PRAGMA user_version=1;"
            ).unwrap();
            let cipher = XChaCha20Poly1305::new((&key).into());
            let mut nonce = [0u8; 24];
            OsRng.fill_bytes(&mut nonce);
            let aad = legacy_item_aad(
                item.protocol_version,
                &item.id,
                &item.origin_device,
                &item.source_name,
                item.created_at,
                item.expires_at,
                &item.kind,
                &item.content_hash,
            );
            let ciphertext = cipher
                .encrypt(
                    &XNonce::from(nonce),
                    Payload {
                        msg: item.text.as_bytes(),
                        aad: &aad,
                    },
                )
                .unwrap();
            conn.execute(
                "INSERT INTO items(id,origin_device,protocol_version,sender_sequence,source_name,created_at,expires_at,kind,content_hash,nonce,ciphertext,pinned) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,0)",
                params![item.id,item.origin_device,item.protocol_version,item.sender_sequence,item.source_name,item.created_at,item.expires_at,item.kind,item.content_hash,nonce.as_slice(),ciphertext],
            ).unwrap();
            conn.execute(
                "INSERT INTO sync_seen(item_id,content_hash,received_at) VALUES(?1,?2,?3)",
                params![item.id, item.content_hash, now_ms()],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sync_seen(item_id,content_hash,received_at) VALUES(?1,?2,?3)",
                params![orphan_id, orphan_hash, now_ms()],
            )
            .unwrap();
        }

        let store = Store::open(&path, key).unwrap();
        assert_eq!(
            store
                .conn
                .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
        assert_eq!(store.item(&item.id).unwrap().unwrap().text, item.text);
        let item_tag: String = store
            .conn
            .query_row(
                "SELECT content_tag FROM items WHERE id=?1",
                [&item.id],
                |r| r.get(0),
            )
            .unwrap();
        let seen_tag: String = store
            .conn
            .query_row(
                "SELECT content_tag FROM sync_seen WHERE item_id=?1",
                [&item.id],
                |r| r.get(0),
            )
            .unwrap();
        let orphan_tag: String = store
            .conn
            .query_row(
                "SELECT content_tag FROM sync_seen WHERE item_id=?1",
                [orphan_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(item_tag, keyed_content_tag(&key, &item.content_hash));
        assert_eq!(seen_tag, item_tag);
        assert_eq!(orphan_tag, keyed_content_tag(&key, &orphan_hash));
        assert_ne!(item_tag, item.content_hash);
        assert_ne!(orphan_tag, orphan_hash);
        assert!(!hash_privacy_scrub_pending(&store.conn).unwrap());
        for file in [path.clone(), path.with_extension("sqlite-wal")] {
            if let Ok(bytes) = std::fs::read(file) {
                assert!(!bytes
                    .windows(item.content_hash.len())
                    .any(|w| w == item.content_hash.as_bytes()));
                assert!(!bytes
                    .windows(orphan_hash.len())
                    .any(|w| w == orphan_hash.as_bytes()));
            }
        }
    }

    #[test]
    fn unknown_signed_revocation_is_persisted_and_blocks_later_certificate() {
        let dir = tempdir().unwrap();
        let store = Store::open(&dir.path().join("history.sqlite"), [10; 32]).unwrap();
        let device_id = uuid::Uuid::new_v4().to_string();
        let revoked_at = now_ms();
        assert!(!store
            .revoke(&device_id, revoked_at, 1, "signed-revocation")
            .unwrap());
        assert_eq!(
            store.revocations().unwrap(),
            vec![(device_id.clone(), revoked_at, 1, "signed-revocation".into())]
        );
        let peer = PeerRecord {
            device_id: device_id.clone(),
            device_name: "stale device name".into(),
            static_public: vec![1; 32],
            endpoint: String::new(),
            certificate: SignedMemberCertificate {
                certificate: MemberCertificate {
                    version: 1,
                    mesh_id: uuid::Uuid::new_v4().to_string(),
                    device_id,
                    device_name: "stale device name".into(),
                    static_public: "stale-public-key".into(),
                    issued_at: revoked_at - 1000,
                    item_signing_public: String::new(),
                    platform: String::new(),
                    capabilities: Vec::new(),
                },
                signature: "old-certificate-signature".into(),
            },
            last_seen: 0,
            revoked: false,
            owner: false,
        };
        assert!(store
            .add_device(&peer)
            .unwrap_err()
            .contains("revoked device cannot be added"));
        assert!(store.devices().unwrap().is_empty());
    }

    #[test]
    fn wire_item_metadata_is_bounded() {
        let mut item = sample();
        item.source_name = "n".repeat(MAX_SOURCE_NAME_BYTES + 1);
        assert!(validate_wire_item(&item)
            .unwrap_err()
            .contains("source name"));
        item = sample();
        item.sender_sequence = i64::MAX as u64 + 1;
        assert!(validate_wire_item(&item).unwrap_err().contains("sequence"));
        item = sample();
        item.created_at = -1;
        assert!(validate_wire_item(&item).unwrap_err().contains("negative"));
        item = sample();
        item.created_at = now_ms() + MAX_FUTURE_CLOCK_SKEW_MS + 1000;
        item.expires_at = item.created_at + 60_000;
        assert!(validate_wire_item(&item).unwrap_err().contains("future"));
        item = sample();
        item.expires_at = item.created_at + MAX_ITEM_LIFETIME_MS + 1;
        assert!(validate_wire_item(&item).unwrap_err().contains("30 days"));
    }

    #[test]
    fn local_sequence_never_exceeds_sqlite_integer_range() {
        let dir = tempdir().unwrap();
        let store = Store::open(&dir.path().join("history.sqlite"), [13; 32]).unwrap();
        store
            .set_meta("local_sequence", &(i64::MAX as u64 - 1).to_string())
            .unwrap();
        assert_eq!(store.next_sequence().unwrap(), i64::MAX as u64);
        assert!(store.next_sequence().unwrap_err().contains("exhausted"));
        assert_eq!(
            store.meta("local_sequence").unwrap().unwrap(),
            i64::MAX.to_string()
        );
    }
    fn pin_update(
        item: &WireItem,
        actor: &str,
        revision: u64,
        pinned: bool,
    ) -> crate::model::SignedPinState {
        crate::model::SignedPinState {
            version: 1,
            mesh_id: uuid::Uuid::new_v4().to_string(),
            id: item.id.clone(),
            pinned,
            actor_device: actor.to_string(),
            revision,
            changed_at: now_ms(),
            signature: "Synthetic storage-layer signature; core verification is tested separately"
                .into(),
        }
    }

    #[test]
    fn pinned_expired_items_are_retained_and_expire_immediately_when_unpinned() {
        let directory = tempdir().unwrap();
        let mut store = Store::open(&directory.path().join("history.sqlite"), [31; 32]).unwrap();
        store.set_setting("retention_hours", "24").unwrap();
        // Older than this device's 24-hour retention.
        let mut item = sample_text_at("Pinned beyond retention", now_ms() - 25 * 60 * 60 * 1000);
        item.expires_at = now_ms() - 60 * 60 * 1000;
        let actor = uuid::Uuid::new_v4().to_string();
        let mut update = pin_update(&item, &actor, 1, true);
        assert!(store.apply_pin(&update).unwrap());
        assert!(store.capture(&item, 500).unwrap());
        assert!(store.history(None, 500).unwrap()[0].pinned);
        assert_eq!(store.active_item_ids(500).unwrap(), vec![item.id.clone()]);
        update.revision = 2;
        update.pinned = false;
        assert!(store.apply_pin(&update).unwrap());
        assert!(store.history(None, 500).unwrap().is_empty());
        assert!(store.active_item_ids(500).unwrap().is_empty());
    }

    #[test]
    fn simultaneous_pin_updates_use_stable_actor_tie_breaking() {
        let first_directory = tempdir().unwrap();
        let second_directory = tempdir().unwrap();
        let mut first =
            Store::open(&first_directory.path().join("history.sqlite"), [32; 32]).unwrap();
        let mut second =
            Store::open(&second_directory.path().join("history.sqlite"), [33; 32]).unwrap();
        let item = sample();
        first.capture(&item, 500).unwrap();
        second.capture(&item, 500).unwrap();
        let lower = pin_update(&item, "00000000-0000-0000-0000-000000000001", 2, false);
        let mut higher = lower.clone();
        higher.actor_device = "00000000-0000-0000-0000-000000000002".into();
        higher.pinned = true;
        first.apply_pin(&lower).unwrap();
        first.apply_pin(&higher).unwrap();
        second.apply_pin(&higher).unwrap();
        assert!(!second.apply_pin(&lower).unwrap());
        assert!(first.history(None, 1).unwrap()[0].pinned);
        assert!(second.history(None, 1).unwrap()[0].pinned);
        let mut modified = higher;
        modified.pinned = false;
        assert!(first
            .apply_pin(&modified)
            .unwrap_err()
            .contains("authenticated preference"));
    }

    #[test]
    fn binary_history_uses_a_small_encrypted_authenticated_preview() {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let directory = tempdir().unwrap();
        let mut store = Store::open(&directory.path().join("history.sqlite"), [34; 32]).unwrap();
        let mut item = sample_text("report.bin");
        item.kind = "file".into();
        item.representations = vec![crate::payload::Representation {
            mime_type: "application/octet-stream".into(),
            name: Some("report.bin".into()),
            data_base64: STANDARD.encode(vec![7; 1024 * 1024]),
        }];
        item.content_hash = crate::payload::content_hash(&item.text, &item.representations);
        store.capture(&item, 500).unwrap();
        let bytes: Vec<u8> = store
            .conn
            .query_row(
                "SELECT ciphertext FROM item_previews WHERE id=?1",
                [&item.id],
                |row| row.get(0),
            )
            .unwrap();
        assert!(bytes.len() < 1024);
        assert!(!bytes.windows(10).any(|window| window == b"report.bin"));
        assert_eq!(
            store.history(Some("report.bin"), 1).unwrap()[0].representations[0].size,
            1024 * 1024
        );
        store
            .conn
            .execute(
                "UPDATE item_previews SET ciphertext=?2 WHERE id=?1",
                params![item.id, vec![0u8; bytes.len()]],
            )
            .unwrap();
        assert!(store
            .history(None, 1)
            .unwrap_err()
            .contains("authentication"));
    }
}
