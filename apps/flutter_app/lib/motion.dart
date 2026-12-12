import 'dart:math' as math;

import 'package:flutter/material.dart';

/// Arcade's motion spec v2 (Link 1.3.5, STANDARD §4.1), shared with the other
/// Arcade apps. The values are Link 1.3.5's `ArcadeTokens` motion tokens; the
/// vendored kit (Link 1.2.0) predates them, so they live here until the next
/// kit sync. Reduced motion (the OS setting, read through
/// `MediaQuery.disableAnimations`) sets every duration to zero.
abstract final class ArcadeMotion {
  /// Overlay and popup enter: fade in and scale up from [overlayFromScale].
  static const Duration overlayIn = Duration(milliseconds: 160);

  /// Exit: a fade this long, or instant.
  static const Duration overlayOut = Duration(milliseconds: 100);

  /// Popovers, menus and dialogs: from [popoverFromScale] at the trigger.
  static const Duration popoverIn = Duration(milliseconds: 140);

  /// Press feedback: [pressScale], on pointer press only.
  static const Duration press = Duration(milliseconds: 120);

  /// Hover highlight fade-in.
  static const Duration hoverIn = Duration(milliseconds: 80);

  /// The one spring (drag and reorder) settles in about this long.
  static const Duration spring = Duration(milliseconds: 200);

  static const Cubic easeOut = Cubic(0.23, 1, 0.32, 1);
  static const double overlayFromScale = 0.97;
  static const double popoverFromScale = 0.96;
  static const double pressScale = 0.97;
  static const double springMass = 1;
  static const double springStiffness = 600;
  static const double springDamping = 44;

  /// Whether the platform asks for reduced motion.
  static bool reduced(BuildContext context) =>
      MediaQuery.maybeOf(context)?.disableAnimations ?? false;

  /// [duration], or zero under reduced motion.
  static Duration of(BuildContext context, Duration duration) =>
      reduced(context) ? Duration.zero : duration;

  /// Menus (`PopupMenuButton.popUpAnimationStyle`): in over [popoverIn] on
  /// [easeOut], out over [overlayOut]; none under reduced motion.
  static AnimationStyle popover(BuildContext context) => reduced(context)
      ? AnimationStyle.noAnimation
      : const AnimationStyle(
          duration: popoverIn,
          reverseDuration: overlayOut,
          curve: easeOut,
          reverseCurve: Curves.linear,
        );
}

/// The picker's entrance curve (kept for the picker's own code).
const Cubic pickerEnterCurve = ArcadeMotion.easeOut;

/// Shows a dialog that fades in and scales up from 0.96 over 140 ms and fades
/// out over 100 ms (motion spec v2), with the same barrier and dismiss
/// behaviour as `showDialog`. Keys reach it from its first frame.
Future<T?> showArcadeDialog<T>({
  required BuildContext context,
  required WidgetBuilder builder,
  bool barrierDismissible = true,
}) {
  final theme = Theme.of(context);
  return showGeneralDialog<T>(
    context: context,
    barrierDismissible: barrierDismissible,
    barrierLabel: MaterialLocalizations.of(context).modalBarrierDismissLabel,
    barrierColor: theme.dialogTheme.barrierColor ?? Colors.black54,
    transitionDuration: ArcadeMotion.of(context, ArcadeMotion.popoverIn),
    pageBuilder: (_, __, ___) => SafeArea(child: Builder(builder: builder)),
    transitionBuilder: (_, animation, __, child) {
      final curved = CurvedAnimation(
          parent: animation,
          curve: ArcadeMotion.easeOut,
          reverseCurve: Curves.linear);
      return FadeTransition(
        opacity: curved,
        child: ScaleTransition(
          scale: Tween<double>(begin: ArcadeMotion.popoverFromScale, end: 1)
              .animate(curved),
          child: child,
        ),
      );
    },
  );
}

/// Press feedback (motion spec v2): scales [child] to 0.97 over 120 ms while
/// a pointer presses it. Keyboard activation doesn't move it.
class ArcadePressScale extends StatefulWidget {
  const ArcadePressScale({super.key, required this.child});

  final Widget child;

  @override
  State<ArcadePressScale> createState() => _ArcadePressScaleState();
}

class _ArcadePressScaleState extends State<ArcadePressScale> {
  bool _pressed = false;

  void _set(bool pressed) {
    if (pressed != _pressed) setState(() => _pressed = pressed);
  }

  @override
  Widget build(BuildContext context) => Listener(
        onPointerDown: (_) => _set(true),
        onPointerUp: (_) => _set(false),
        onPointerCancel: (_) => _set(false),
        child: AnimatedScale(
          scale: _pressed ? ArcadeMotion.pressScale : 1,
          duration: ArcadeMotion.of(context, ArcadeMotion.press),
          curve: ArcadeMotion.easeOut,
          child: widget.child,
        ),
      );
}

/// The kit's focus ring (STANDARD: 2 px accent, 2 px outside the element),
/// drawn over [child] while [visible]. It takes no space, so showing it never
/// moves anything.
class ArcadeFocusRing extends StatelessWidget {
  const ArcadeFocusRing({
    super.key,
    required this.visible,
    required this.color,
    required this.child,
    this.radius = 6,
  });

  final bool visible;
  final Color color;
  final double radius;
  final Widget child;

  /// The ring's width and its gap from the element (the kit's `focusRing`
  /// and `focusOffset`).
  static const double width = 2;
  static const double offset = 2;

  @override
  Widget build(BuildContext context) => CustomPaint(
        foregroundPainter: visible ? FocusRingPainter(color, radius) : null,
        child: child,
      );
}

/// Paints [ArcadeFocusRing]'s ring around the painted box.
class FocusRingPainter extends CustomPainter {
  FocusRingPainter(this.color, this.radius);

  final Color color;
  final double radius;

  @override
  void paint(Canvas canvas, Size size) {
    const inset = ArcadeFocusRing.offset + ArcadeFocusRing.width / 2;
    final rect = (Offset.zero & size).inflate(inset);
    canvas.drawRRect(
      RRect.fromRectAndRadius(rect, Radius.circular(radius + inset)),
      Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = ArcadeFocusRing.width
        ..color = color,
    );
  }

  @override
  bool shouldRepaint(FocusRingPainter oldDelegate) =>
      oldDelegate.color != color || oldDelegate.radius != radius;
}

/// A tappable surface on the motion spec and the kit's focus ring: hover
/// fades in over 80 ms, a pointer press scales it to 0.97, and keyboard focus
/// draws the 2 px accent ring instead of a fill.
class ArcadeTappable extends StatefulWidget {
  const ArcadeTappable({
    super.key,
    required this.onTap,
    required this.child,
    this.borderRadius = 6,
    this.hoverColor,
    this.onHover,
    this.canRequestFocus = true,
    this.pressFeedback = true,
  });

  final VoidCallback? onTap;
  final Widget child;
  final double borderRadius;
  final Color? hoverColor;
  final ValueChanged<bool>? onHover;
  final bool canRequestFocus;
  final bool pressFeedback;

  @override
  State<ArcadeTappable> createState() => _ArcadeTappableState();
}

class _ArcadeTappableState extends State<ArcadeTappable> {
  bool _focused = false;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final radius = BorderRadius.circular(widget.borderRadius);
    final ink = InkWell(
      onTap: widget.onTap,
      onHover: widget.onHover,
      canRequestFocus: widget.canRequestFocus,
      onFocusChange: (focused) => setState(() => _focused = focused),
      borderRadius: radius,
      hoverColor: widget.hoverColor ?? theme.hoverColor,
      hoverDuration: ArcadeMotion.of(context, ArcadeMotion.hoverIn),
      // The ring shows keyboard focus; no fill on top of it.
      focusColor: Colors.transparent,
      child: widget.child,
    );
    return ArcadeFocusRing(
      // Only keyboard focus draws the ring, not a click.
      visible: _focused &&
          FocusManager.instance.highlightMode == FocusHighlightMode.traditional,
      color: theme.colorScheme.primary,
      radius: widget.borderRadius,
      child: widget.pressFeedback && widget.onTap != null
          ? ArcadePressScale(child: ink)
          : ink,
    );
  }
}

/// Every text size inside an overlay is at least [minimum] logical pixels
/// (the suite's overlay text floor), on top of the user's own text scaling.
class OverlayTextFloor extends TextScaler {
  const OverlayTextFloor(this.base, {this.minimum = 14});

  final TextScaler base;
  final double minimum;

  @override
  double scale(double fontSize) => base.scale(math.max(fontSize, minimum));

  @override
  // ignore: deprecated_member_use
  double get textScaleFactor => base.textScaleFactor;

  @override
  bool operator ==(Object other) =>
      other is OverlayTextFloor &&
      other.base == base &&
      other.minimum == minimum;

  @override
  int get hashCode => Object.hash(base, minimum);
}

/// Scrolling that feels the same in every Arcade app on the desktop: no
/// overscroll glow or stretch and no bounce at the ends (macOS included). The
/// wheel moves by the platform's own step, as in the other Arcade apps, and
/// never animates. Phones keep their platform's own feel.
class ArcadeScrollBehavior extends MaterialScrollBehavior {
  const ArcadeScrollBehavior();

  static bool _isDesktop(TargetPlatform platform) =>
      platform == TargetPlatform.linux ||
      platform == TargetPlatform.windows ||
      platform == TargetPlatform.macOS;

  @override
  ScrollPhysics getScrollPhysics(BuildContext context) =>
      _isDesktop(getPlatform(context))
          ? const ClampingScrollPhysics()
          : super.getScrollPhysics(context);

  @override
  Widget buildOverscrollIndicator(
          BuildContext context, Widget child, ScrollableDetails details) =>
      _isDesktop(getPlatform(context))
          ? child
          : super.buildOverscrollIndicator(context, child, details);
}
