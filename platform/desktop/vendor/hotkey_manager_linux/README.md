# Linux shortcut adapter patch

Vendored hotkey_manager_linux 0.2.0 (MIT), from leanflutter/hotkey_manager.
Kept API-compatible with the upstream plugin. Fixes undefined pointers on
unknown/unregistered shortcuts, propagates keybinder registration conflicts,
and corrects event ownership. Required by current Clang builds. Ordinary Space
uses its physical-key identity instead of the upstream reverse map's keypad
Space alias, so the default Ctrl+Shift+Space binding works on X11. The meta modifier
grabs Super (GDK_SUPER_MASK) rather than Meta, which X keymaps share with Alt,
so Super chords register on X11.
