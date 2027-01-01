import 'package:flutter/foundation.dart';

enum FloatingWindowLayout {
  pill('pill'),
  compact('compact'),
  card('card');

  const FloatingWindowLayout(this.wireValue);

  final String wireValue;

  static FloatingWindowLayout fromWire(Object? value) => switch (value) {
    'pill' => FloatingWindowLayout.pill,
    'card' => FloatingWindowLayout.card,
    _ => FloatingWindowLayout.compact,
  };
}

enum FloatingWindowTheme {
  mildGlass('mild_glass'),
  darkGlass('dark_glass'),
  lightGlass('light_glass'),
  oled('oled');

  const FloatingWindowTheme(this.wireValue);

  final String wireValue;

  static FloatingWindowTheme fromWire(Object? value) => switch (value) {
    'dark_glass' => FloatingWindowTheme.darkGlass,
    'light_glass' => FloatingWindowTheme.lightGlass,
    'oled' => FloatingWindowTheme.oled,
    _ => FloatingWindowTheme.mildGlass,
  };
}

enum FloatingWindowStyle {
  mono('mono'),
  frost('frost'),
  warm('warm'),
  vibrant('vibrant');

  const FloatingWindowStyle(this.wireValue);

  final String wireValue;

  static FloatingWindowStyle fromWire(Object? value) => switch (value) {
    'frost' => FloatingWindowStyle.frost,
    'warm' => FloatingWindowStyle.warm,
    'vibrant' => FloatingWindowStyle.vibrant,
    _ => FloatingWindowStyle.mono,
  };
}

@immutable
class FloatingWindowConfig {
  const FloatingWindowConfig({
    this.enabled = false,
    this.layout = FloatingWindowLayout.compact,
    this.theme = FloatingWindowTheme.mildGlass,
    this.style = FloatingWindowStyle.mono,
    this.scale = 100,
    this.opacity = 96,
    this.x = -1,
    this.y = -1,
    this.locked = false,
    this.clickThrough = true,
    this.snapToEdge = true,
    this.doubleClickOpen = true,
    this.showSpeed = true,
    this.showTotal = true,
    this.showProxyTotal = true,
    this.showSparkline = true,
    this.showTun = true,
    this.showNode = false,
  });

  final bool enabled;
  final FloatingWindowLayout layout;
  final FloatingWindowTheme theme;
  final FloatingWindowStyle style;
  final int scale;
  final int opacity;
  final int x;
  final int y;
  final bool locked;
  final bool clickThrough;
  final bool snapToEdge;
  final bool doubleClickOpen;
  final bool showSpeed;
  final bool showTotal;
  final bool showProxyTotal;
  final bool showSparkline;
  final bool showTun;
  final bool showNode;

  FloatingWindowConfig copyWith({
    bool? enabled,
    FloatingWindowLayout? layout,
    FloatingWindowTheme? theme,
    FloatingWindowStyle? style,
    int? scale,
    int? opacity,
    int? x,
    int? y,
    bool? locked,
    bool? clickThrough,
    bool? snapToEdge,
    bool? doubleClickOpen,
    bool? showSpeed,
    bool? showTotal,
    bool? showProxyTotal,
    bool? showSparkline,
    bool? showTun,
    bool? showNode,
  }) {
    return FloatingWindowConfig(
      enabled: enabled ?? this.enabled,
      layout: layout ?? this.layout,
      theme: theme ?? this.theme,
      style: style ?? this.style,
      scale: (scale ?? this.scale).clamp(75, 145),
      opacity: (opacity ?? this.opacity).clamp(30, 100),
      x: x ?? this.x,
      y: y ?? this.y,
      locked: locked ?? this.locked,
      clickThrough: clickThrough ?? this.clickThrough,
      snapToEdge: snapToEdge ?? this.snapToEdge,
      doubleClickOpen: doubleClickOpen ?? this.doubleClickOpen,
      showSpeed: showSpeed ?? this.showSpeed,
      showTotal: showTotal ?? this.showTotal,
      showProxyTotal: showProxyTotal ?? this.showProxyTotal,
      showSparkline: showSparkline ?? this.showSparkline,
      showTun: showTun ?? this.showTun,
      showNode: showNode ?? this.showNode,
    );
  }

  Map<String, Object?> toJson() => {
    'enabled': enabled,
    'layout': layout.wireValue,
    'theme': theme.wireValue,
    'style': style.wireValue,
    'scale': scale,
    'opacity': opacity,
    'x': x,
    'y': y,
    'locked': locked,
    'clickThrough': clickThrough,
    'snapToEdge': snapToEdge,
    'doubleClickOpen': doubleClickOpen,
    'showSpeed': showSpeed,
    'showTotal': showTotal,
    'showProxyTotal': showProxyTotal,
    'showSparkline': showSparkline,
    'showTun': showTun,
    'showNode': showNode,
  };

  factory FloatingWindowConfig.fromJson(Map<String, dynamic> json) {
    bool readBool(String key, bool fallback) {
      final value = json[key];
      return value is bool ? value : fallback;
    }

    int readInt(String key, int fallback) {
      final value = json[key];
      return value is num ? value.toInt() : fallback;
    }

    return FloatingWindowConfig(
      enabled: readBool('enabled', false),
      layout: FloatingWindowLayout.fromWire(json['layout']),
      theme: FloatingWindowTheme.fromWire(json['theme']),
      style: FloatingWindowStyle.fromWire(json['style']),
      scale: readInt('scale', 100).clamp(75, 145),
      opacity: readInt('opacity', 96).clamp(30, 100),
      x: readInt('x', -1),
      y: readInt('y', -1),
      locked: readBool('locked', false),
      clickThrough: readBool('clickThrough', true),
      snapToEdge: readBool('snapToEdge', true),
      doubleClickOpen: readBool('doubleClickOpen', true),
      showSpeed: readBool('showSpeed', true),
      showTotal: readBool('showTotal', true),
      showProxyTotal: readBool('showProxyTotal', true),
      showSparkline: readBool('showSparkline', true),
      showTun: readBool('showTun', true),
      showNode: readBool('showNode', false),
    );
  }

  @override
  bool operator ==(Object other) {
    if (identical(this, other)) return true;
    return other is FloatingWindowConfig &&
        other.enabled == enabled &&
        other.layout == layout &&
        other.theme == theme &&
        other.style == style &&
        other.scale == scale &&
        other.opacity == opacity &&
        other.x == x &&
        other.y == y &&
        other.locked == locked &&
        other.clickThrough == clickThrough &&
        other.snapToEdge == snapToEdge &&
        other.doubleClickOpen == doubleClickOpen &&
        other.showSpeed == showSpeed &&
        other.showTotal == showTotal &&
        other.showProxyTotal == showProxyTotal &&
        other.showSparkline == showSparkline &&
        other.showTun == showTun &&
        other.showNode == showNode;
  }

  @override
  int get hashCode => Object.hash(
    enabled,
    layout,
    theme,
    style,
    scale,
    opacity,
    x,
    y,
    locked,
    clickThrough,
    snapToEdge,
    doubleClickOpen,
    showSpeed,
    showTotal,
    showProxyTotal,
    showSparkline,
    showTun,
    showNode,
  );
}
