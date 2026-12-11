import 'package:flutter/material.dart';

/// Arcade's motion spec v2, shared with the other Arcade apps: overlays
/// enter in 160 ms on this ease-out curve, fading in and scaling from 0.97.
const Cubic pickerEnterCurve = Cubic(0.23, 1, 0.32, 1);

/// Scrolling that feels the same in every Arcade app on the desktop: no
/// overscroll glow or stretch and no bounce at the ends (macOS included).
/// Phones keep their platform's own feel.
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
