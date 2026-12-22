part of '../app.dart';

/// The quick overlay (Template B): a 44 px search field, quick filters,
/// 40 px clip rows and a hint bar. Keyboard first: arrows move, Enter pastes,
/// Ctrl/⌘+Enter pastes as plain text, Tab or Ctrl/⌘+1…5 changes the filter,
/// Space previews the clip in Arcade Look, Esc closes.
class MeshOverlay extends StatefulWidget {
  const MeshOverlay({super.key, required this.controller});

  final AppController controller;

  @override
  State<MeshOverlay> createState() => _MeshOverlayState();
}

class _MeshOverlayState extends State<MeshOverlay>
    with SingleTickerProviderStateMixin {
  final _search = TextEditingController();
  final _focus = FocusNode();
  final _scroll = ScrollController();
  String? _selectedItemId;
  PickerFilter _filter = PickerFilter.all;

  /// The entrance (motion spec v2): 160 ms ease-out, fade in and scale from
  /// 0.97, played once the window is on screen. The window takes keys from
  /// its first frame either way.
  late final AnimationController _entrance =
      AnimationController(vsync: this, duration: ArcadeMotion.overlayIn);
  late final Animation<double> _entranceCurve =
      CurvedAnimation(parent: _entrance, curve: pickerEnterCurve);
  late final Animation<double> _entranceScale =
      Tween<double>(begin: 0.97, end: 1).animate(_entranceCurve);
  Timer? _entranceFallback;

  List<ClipboardItem>? _filteredSource;
  PickerFilter? _filteredFor;
  List<ClipboardItem> _filtered = const [];

  List<ClipboardItem> get _visible {
    final source = widget.controller.overlayItems;
    if (!identical(source, _filteredSource) || _filteredFor != _filter) {
      _filteredSource = source;
      _filteredFor = _filter;
      _filtered = _filter == PickerFilter.all
          ? source
          : source.where(_filter.matches).toList(growable: false);
    }
    return _filtered;
  }

  void _setFilter(PickerFilter filter) {
    if (filter == _filter) return;
    setState(() {
      _filter = filter;
      _selectedItemId = null;
    });
    if (_scroll.hasClients) _scroll.jumpTo(0);
  }

  void _stepFilter(int step) {
    const filters = PickerFilter.values;
    _setFilter(filters[(_filter.index + step) % filters.length]);
  }

  /// Arcade Look's Quick Look for the selected clip, when Look is installed
  /// and offers it for this kind of clip (images, files, links).
  LinkItemAction? _previewAction(ClipboardItem item) {
    for (final action in widget.controller.linkActions(item)) {
      if (action.peer == 'arcade.look' &&
          action.action == 'look.preview' &&
          action.enabled) {
        return action;
      }
    }
    return null;
  }

  void _playEntrance() {
    _entranceFallback?.cancel();
    _entranceFallback = null;
    if (!mounted || _entrance.isAnimating || _entrance.value == 1) return;
    // Reduced motion, or a compositor (Hyprland) that animates the window
    // itself: only one entrance plays (motion spec v2).
    if (ArcadeMotion.reduced(context) ||
        widget.controller.compositorAnimatesPicker) {
      _entrance.value = 1;
    } else {
      unawaited(_entrance.forward());
    }
  }

  void _onScreenChanged() {
    if (widget.controller.overlayOnScreen.value) _playEntrance();
  }

  bool get _picking => widget.controller.linkPickFor != null;

  int _selectedIndex(List<ClipboardItem> items) {
    if (items.isEmpty) return 0;
    final index = items.indexWhere((item) => item.id == _selectedItemId);
    return index < 0 ? 0 : index;
  }

  void _selectCurrent({bool plainText = false}) {
    final items = _visible;
    if (items.isEmpty) return;
    unawaited(widget.controller.selectOverlayItem(items[_selectedIndex(items)],
        plainText: plainText && !_picking));
  }

  void _revealSelection(int index) {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_scroll.hasClients) return;
      const rowExtent = ArcadeTokens.rowOverlay + ArcadeTokens.space2;
      final rowTop = index * rowExtent;
      final rowBottom = rowTop + rowExtent;
      final viewportTop = _scroll.offset;
      final viewportBottom = viewportTop + _scroll.position.viewportDimension;
      final target = rowTop < viewportTop
          ? rowTop
          : rowBottom > viewportBottom
              ? rowBottom - _scroll.position.viewportDimension
              : null;
      // Keyboard moves are never animated (motion spec v2).
      if (target != null) {
        _scroll.jumpTo(
            target.clamp(0.0, _scroll.position.maxScrollExtent).toDouble());
      }
    });
  }

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _focus.requestFocus());
    final onScreen = widget.controller.overlayOnScreen;
    onScreen.addListener(_onScreenChanged);
    if (onScreen.value) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _playEntrance());
    } else {
      // Never leave the picker unseen if the window doesn't say it showed.
      _entranceFallback =
          Timer(const Duration(milliseconds: 300), _playEntrance);
    }
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (MediaQuery.disableAnimationsOf(context)) {
      _entrance.value = 1;
    }
  }

  @override
  void dispose() {
    _entranceFallback?.cancel();
    widget.controller.overlayOnScreen.removeListener(_onScreenChanged);
    _entrance.dispose();
    _search.dispose();
    _focus.dispose();
    _scroll.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = arcadeColors(context);
    final controller = widget.controller;
    final items = _visible;
    final selectedIndex = _selectedIndex(items);
    final mod = Platform.isMacOS ? '⌘' : 'Ctrl';
    final enterLabel = _picking
        ? 'Choose'
        : controller.desktopCapabilities?.paste == false
            ? 'Copy'
            : 'Paste';
    final media = MediaQuery.of(context);
    return MediaQuery(
      // Overlay text is at least 14 px (the suite's overlay floor).
      data: media.copyWith(textScaler: OverlayTextFloor(media.textScaler)),
      child: Scaffold(
        backgroundColor: c.bg,
        body: Focus(
          autofocus: true,
          onKeyEvent: _onKeyEvent,
          child: SafeArea(
            child: FadeTransition(
              opacity: _entranceCurve,
              child: ScaleTransition(
                scale: _entranceScale,
                child: Container(
                  decoration: BoxDecoration(
                    color: c.panel,
                    border: Border.all(color: c.line),
                    borderRadius: const BorderRadius.all(
                        Radius.circular(ArcadeTokens.radiusLg)),
                  ),
                  clipBehavior: Clip.antiAlias,
                  child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Padding(
                          padding: const EdgeInsets.fromLTRB(
                              ArcadeTokens.space10,
                              ArcadeTokens.space10,
                              ArcadeTokens.space10,
                              ArcadeTokens.space6),
                          child: CallbackShortcuts(
                            bindings: {
                              for (final key in const [
                                LogicalKeyboardKey.arrowUp,
                                LogicalKeyboardKey.arrowDown,
                                LogicalKeyboardKey.home,
                                LogicalKeyboardKey.end,
                              ])
                                SingleActivator(key): () => _handleKey(key),
                              const SingleActivator(LogicalKeyboardKey.enter,
                                      control: true):
                                  () => _selectCurrent(plainText: true),
                              const SingleActivator(LogicalKeyboardKey.enter,
                                      meta: true):
                                  () => _selectCurrent(plainText: true),
                              const SingleActivator(LogicalKeyboardKey.tab):
                                  () => _stepFilter(1),
                              const SingleActivator(LogicalKeyboardKey.tab,
                                  shift: true): () => _stepFilter(-1),
                              for (final (index, key)
                                  in _filterDigits.indexed) ...{
                                SingleActivator(key, control: true): () =>
                                    _setFilter(PickerFilter.values[index]),
                                SingleActivator(key, meta: true): () =>
                                    _setFilter(PickerFilter.values[index]),
                              },
                            },
                            child: ArcadeSearchField(
                              controller: _search,
                              focusNode: _focus,
                              height: ArcadeTokens.overlaySearch,
                              hint: _picking
                                  ? 'Choose a clip for ${controller.linkPickFor}'
                                  : 'Search clips',
                              onSubmitted: (_) => _selectCurrent(),
                              onEscape: controller.dismissOverlay,
                              onChanged: (value) {
                                setState(() => _selectedItemId = null);
                                WidgetsBinding.instance
                                    .addPostFrameCallback((_) {
                                  if (mounted && _scroll.hasClients) {
                                    _scroll.jumpTo(0);
                                  }
                                });
                                unawaited(controller.searchOverlay(value));
                              },
                            ),
                          ),
                        ),
                        _PickerFilterBar(
                          selected: _filter,
                          modifier: mod,
                          onSelected: (filter) {
                            _setFilter(filter);
                            _focus.requestFocus();
                          },
                        ),
                        SizedBox(
                          height: ArcadeTokens.space2,
                          child: controller.overlaySearchLoading
                              ? const LinearProgressIndicator(
                                  minHeight: ArcadeTokens.space2)
                              : null,
                        ),
                        Padding(
                          padding: const EdgeInsets.symmetric(
                              horizontal: ArcadeTokens.space10),
                          child: Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              children: [
                                if (controller.status?.paused == true)
                                  Padding(
                                    padding: const EdgeInsets.only(
                                        top: ArcadeTokens.space6),
                                    child: ArcadeNotice(
                                        'Nothing you copy is being saved or shared.',
                                        tone: ArcadeTone.warn,
                                        title: 'Private mode is on',
                                        action: ArcadeButton(
                                            label: 'Turn off',
                                            small: true,
                                            onPressed: () => controller
                                                .setPrivatePause(false,
                                                    cause: 'picker'))),
                                  ),
                                LinkWorkStatus(controller: controller),
                                WaitingPhoto(controller: controller),
                                if (controller.error case final error?)
                                  Padding(
                                    padding: const EdgeInsets.only(
                                        top: ArcadeTokens.space6),
                                    child: ArcadeNotice(error,
                                        tone: ArcadeTone.danger),
                                  ),
                                if (controller.notice case final notice?)
                                  Padding(
                                    padding: const EdgeInsets.only(
                                        top: ArcadeTokens.space6),
                                    child: ArcadeNotice(notice),
                                  ),
                              ]),
                        ),
                        Expanded(
                          child: items.isEmpty
                              ? Center(
                                  child: SingleChildScrollView(
                                    padding: const EdgeInsets.all(
                                        ArcadeTokens.space16),
                                    child: _filter != PickerFilter.all &&
                                            controller.overlayItems.isNotEmpty
                                        ? ArcadeEmptyState(
                                            icon: 'search',
                                            title: _search.text.isEmpty
                                                ? 'No ${_filter.label.toLowerCase()} in recent clips'
                                                : 'No matching ${_filter.label.toLowerCase()}',
                                            message:
                                                'Press $mod+1 to see all clips.',
                                          )
                                        : ArcadeEmptyState(
                                            icon: _search.text.isEmpty
                                                ? 'clipboard'
                                                : 'search',
                                            title: _search.text.isEmpty
                                                ? 'Nothing copied yet'
                                                : 'No matching clips',
                                            message: _search.text.isEmpty
                                                ? 'Copy something on any of your devices and it shows up here.'
                                                : 'Try a different word, or press Esc to clear the search.',
                                          ),
                                  ),
                                )
                              : ListView.builder(
                                  controller: _scroll,
                                  padding:
                                      const EdgeInsets.all(ArcadeTokens.space6),
                                  itemExtent: ArcadeTokens.rowOverlay +
                                      ArcadeTokens.space2,
                                  itemCount: items.length,
                                  itemBuilder: (context, index) => Padding(
                                    padding: const EdgeInsets.only(
                                        bottom: ArcadeTokens.space2),
                                    child: _OverlayClipRow(
                                      item: items[index],
                                      selected: index == selectedIndex,
                                      onTap: () => unawaited(controller
                                          .selectOverlayItem(items[index])),
                                      onHover: (hovering) {
                                        if (hovering) {
                                          setState(() => _selectedItemId =
                                              items[index].id);
                                        }
                                      },
                                    ),
                                  ),
                                ),
                        ),
                        if (items.isNotEmpty &&
                            controller
                                .linkActions(items[selectedIndex])
                                .isNotEmpty)
                          Container(
                            padding: const EdgeInsets.symmetric(
                                horizontal: ArcadeTokens.space10,
                                vertical: ArcadeTokens.space6),
                            decoration: BoxDecoration(
                                border: Border(top: BorderSide(color: c.line))),
                            // One row that scrolls sideways: with many Arcade
                            // apps installed a wrapping bar grew until it
                            // pushed the clip list out of the picker.
                            child: SingleChildScrollView(
                              key: const ValueKey('picker-link-actions'),
                              scrollDirection: Axis.horizontal,
                              child: Row(children: [
                                for (final (index, action) in controller
                                    .linkActions(items[selectedIndex])
                                    .indexed) ...[
                                  if (index > 0)
                                    const SizedBox(width: ArcadeTokens.space6),
                                  _OverlayLinkAction(
                                    action: action,
                                    onPressed: action.enabled
                                        ? () => controller.invokeItemAction(
                                            items[selectedIndex], action)
                                        : null,
                                  ),
                                ],
                              ]),
                            ),
                          ),
                        ArcadeHintBar([
                          (const ['↵'], enterLabel),
                          if (!_picking) ([mod, '↵'], 'Paste as plain text'),
                          if (items.isNotEmpty &&
                              _search.text.isEmpty &&
                              _previewAction(items[selectedIndex]) != null)
                            (const ['Space'], 'Preview')
                          else
                            (
                              const ['Esc'],
                              _search.text.isEmpty ? 'Close' : 'Clear search'
                            ),
                        ]),
                      ]),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  KeyEventResult _onKeyEvent(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    final keyboard = HardwareKeyboard.instance;
    if (keyboard.isControlPressed &&
        keyboard.isAltPressed &&
        _visible.isNotEmpty) {
      final item = _visible[_selectedIndex(_visible)];
      for (final action in widget.controller.linkActions(item)) {
        if (action.shortcut.isNotEmpty &&
            event.logicalKey.keyLabel.toUpperCase() == action.shortcut &&
            action.enabled) {
          widget.controller.invokeItemAction(item, action);
          return KeyEventResult.handled;
        }
      }
    }
    if (event.logicalKey == LogicalKeyboardKey.escape) {
      widget.controller.dismissOverlay();
      return KeyEventResult.handled;
    }
    // Space previews in Arcade Look while nothing is typed; otherwise it
    // types a space as usual.
    if (event.logicalKey == LogicalKeyboardKey.space &&
        _search.text.isEmpty &&
        !keyboard.isControlPressed &&
        !keyboard.isAltPressed &&
        !keyboard.isMetaPressed &&
        !keyboard.isShiftPressed &&
        _visible.isNotEmpty) {
      final item = _visible[_selectedIndex(_visible)];
      final preview = _previewAction(item);
      if (preview != null) {
        widget.controller.invokeItemAction(item, preview);
        return KeyEventResult.handled;
      }
    }
    return _handleKey(event.logicalKey);
  }

  KeyEventResult _handleKey(LogicalKeyboardKey key) {
    final items = _visible;
    if (items.isEmpty) return KeyEventResult.ignored;
    final int? next = switch (key) {
      LogicalKeyboardKey.arrowDown =>
        (_selectedIndex(items) + 1) % items.length,
      LogicalKeyboardKey.arrowUp =>
        (_selectedIndex(items) - 1 + items.length) % items.length,
      LogicalKeyboardKey.home => 0,
      LogicalKeyboardKey.end => items.length - 1,
      _ => null,
    };
    if (next != null) {
      setState(() => _selectedItemId = items[next].id);
      _revealSelection(next);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.enter) {
      _selectCurrent();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }
}

class _OverlayClipRow extends StatelessWidget {
  const _OverlayClipRow(
      {required this.item,
      required this.selected,
      required this.onTap,
      required this.onHover});

  final ClipboardItem item;
  final bool selected;
  final VoidCallback onTap;
  final ValueChanged<bool> onHover;

  @override
  Widget build(BuildContext context) {
    final c = arcadeColors(context);
    return ListenableBuilder(
      listenable: _RelativeClock.instance,
      builder: (context, _) => ArcadeOverlayRow(
        title: item.preview.replaceAll(RegExp(r'\s+'), ' ').trim(),
        leading: ArcadeIcon(clipGlyph(item.kind),
            color: selected ? c.accent : c.muted),
        trailing: Row(mainAxisSize: MainAxisSize.min, children: [
          if (item.pinned) ...[
            ArcadeIcon('pin',
                size: ArcadeTokens.iconSize,
                color: c.muted,
                semanticLabel: 'Pinned'),
            const SizedBox(width: ArcadeTokens.space6),
          ],
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 192),
            // A long device name gives way; the time is always whole.
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              Flexible(
                child: Text(item.sourceName,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: ArcadeTokens.textCaption.copyWith(color: c.muted)),
              ),
              Text(' · ${_relativeTime(item.createdAt)}',
                  maxLines: 1,
                  style: ArcadeTokens.textCaption.copyWith(color: c.muted)),
            ]),
          ),
        ]),
        selected: selected,
        onTap: onTap,
        onHover: onHover,
      ),
    );
  }
}

/// A Link action for the selected clip ("Send to Shelf"), with its
/// Ctrl+Alt shortcut as key chips.
class _OverlayLinkAction extends StatelessWidget {
  const _OverlayLinkAction({required this.action, required this.onPressed});

  final LinkItemAction action;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) {
    final c = arcadeColors(context);
    return Tooltip(
      message: action.disabledReason ?? action.title,
      child: ArcadeTappable(
        onTap: onPressed,
        borderRadius: ArcadeTokens.radiusSm,
        hoverColor: c.hover,
        child: Opacity(
          opacity: onPressed == null ? 0.5 : 1,
          child: Padding(
            padding: const EdgeInsets.symmetric(
                horizontal: ArcadeTokens.space8, vertical: ArcadeTokens.space4),
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              PeerGlyph(action.peer, size: ArcadeTokens.iconSize),
              const SizedBox(width: ArcadeTokens.space6),
              Text(action.title,
                  style: ArcadeTokens.textControl.copyWith(color: c.text)),
              const SizedBox(width: ArcadeTokens.space8),
              if (action.shortcut.isNotEmpty)
                ArcadeKeyCombo(['Ctrl', 'Alt', action.shortcut]),
            ]),
          ),
        ),
      ),
    );
  }
}

const _filterDigits = [
  LogicalKeyboardKey.digit1,
  LogicalKeyboardKey.digit2,
  LogicalKeyboardKey.digit3,
  LogicalKeyboardKey.digit4,
  LogicalKeyboardKey.digit5,
];

/// The picker's quick filters: one row of fixed height, so changing the
/// filter never moves the list.
class _PickerFilterBar extends StatelessWidget {
  const _PickerFilterBar(
      {required this.selected,
      required this.modifier,
      required this.onSelected});

  final PickerFilter selected;
  final String modifier;
  final ValueChanged<PickerFilter> onSelected;

  @override
  Widget build(BuildContext context) {
    final c = arcadeColors(context);
    return SizedBox(
      height: ArcadeTokens.controlSm,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: ArcadeTokens.space10),
        // At the picker's width the chips fit at full size; a narrower window
        // (or a large text scale) shrinks the row instead of cutting it off.
        child: FittedBox(
          fit: BoxFit.scaleDown,
          alignment: Alignment.centerLeft,
          child: Row(mainAxisSize: MainAxisSize.min, children: [
            for (final (index, filter) in PickerFilter.values.indexed) ...[
              if (index > 0) const SizedBox(width: ArcadeTokens.space4),
              Tooltip(
                message: '$modifier+${index + 1}',
                child: Semantics(
                  button: true,
                  selected: filter == selected,
                  child: ArcadeTappable(
                    key: ValueKey('picker-filter-${filter.name}'),
                    canRequestFocus: false,
                    onTap: () => onSelected(filter),
                    borderRadius: ArcadeTokens.radiusPill,
                    hoverColor: c.hover,
                    child: Container(
                      height: 24,
                      padding: const EdgeInsets.symmetric(
                          horizontal: ArcadeTokens.space10),
                      alignment: Alignment.center,
                      decoration: BoxDecoration(
                        color: filter == selected ? c.accentSoft : null,
                        borderRadius: const BorderRadius.all(
                            Radius.circular(ArcadeTokens.radiusPill)),
                      ),
                      child: Text(filter.label,
                          style: ArcadeTokens.textCaption.copyWith(
                              color:
                                  filter == selected ? c.accentInk : c.muted)),
                    ),
                  ),
                ),
              ),
            ],
          ]),
        ),
      ),
    );
  }
}
