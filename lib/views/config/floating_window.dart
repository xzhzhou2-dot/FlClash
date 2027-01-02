import 'dart:async';

import 'package:fl_clash/models/floating_window.dart';
import 'package:fl_clash/providers/floating_window.dart';
import 'package:fl_clash/widgets/widgets.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

class FloatingWindowView extends ConsumerStatefulWidget {
  const FloatingWindowView({super.key});

  @override
  ConsumerState<FloatingWindowView> createState() => _FloatingWindowViewState();
}

class _FloatingWindowViewState extends ConsumerState<FloatingWindowView> {
  @override
  void initState() {
    super.initState();
    unawaited(ref.read(floatingWindowConfigProvider.notifier).reload());
  }

  bool _isZh(BuildContext context) =>
      Localizations.localeOf(context).languageCode.toLowerCase().startsWith(
        'zh',
      );

  String _layoutLabel(FloatingWindowLayout layout, bool zh) => switch (layout) {
    FloatingWindowLayout.pill => zh ? '胶囊横条（极简）' : 'Pill Bar',
    FloatingWindowLayout.compact => zh ? '精致双行（推荐）' : 'Compact',
    FloatingWindowLayout.card => zh ? '仪表卡片' : 'Dashboard Card',
  };

  String _themeLabel(FloatingWindowTheme theme, bool zh) => switch (theme) {
    FloatingWindowTheme.mildGlass => zh ? '轻度毛玻璃' : 'Mild Frosted Glass',
    FloatingWindowTheme.darkGlass => zh ? '深色磨砂' : 'Dark Frosted',
    FloatingWindowTheme.lightGlass => zh ? '浅色磨砂' : 'Light Frosted',
    FloatingWindowTheme.oled => zh ? '纯黑高对比' : 'Pure Dark',
  };

  String _styleLabel(FloatingWindowStyle style, bool zh) => switch (style) {
    FloatingWindowStyle.mono => zh ? '极简素雅（无彩色）' : 'Monochrome Minimal',
    FloatingWindowStyle.frost => zh ? '冰蓝冷调' : 'Cool Frost',
    FloatingWindowStyle.warm => zh ? '暖沙微光' : 'Warm Sand',
    FloatingWindowStyle.vibrant => zh ? '多彩仪表' : 'Vibrant Multi-color',
  };

  @override
  Widget build(BuildContext context) {
    final zh = _isZh(context);
    final config = ref.watch(floatingWindowConfigProvider);
    final notifier = ref.read(floatingWindowConfigProvider.notifier);

    return BaseScaffold(
      title: zh ? '悬浮窗' : 'Floating Window',
      body: SectionsView(
        children: [
          generateSection(
            items: [
              ListItem.toggle(
                title: Text(zh ? '启用桌面悬浮窗' : 'Enable Floating Window'),
                subtitle: Text(
                  zh
                      ? '由后台宿主独立渲染，关闭主窗后自动释放前端内存，浮窗仍常驻'
                      : 'Hosted by background daemon; stays alive with minimal RAM after closing main window',
                ),
                value: config.enabled,
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(enabled: value)),
              ),
            ],
          ),
          generateSection(
            title: zh ? '外观与风格' : 'Appearance',
            items: [
              ListItem<FloatingWindowStyle>.options(
                title: Text(zh ? '浮窗风格（配色）' : 'Color Style'),
                options: FloatingWindowStyle.values,
                value: config.style,
                textBuilder: (v) => _styleLabel(v, zh),
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(style: value)),
              ),
              ListItem<FloatingWindowLayout>.options(
                title: Text(zh ? '外观形态' : 'Layout'),
                options: FloatingWindowLayout.values,
                value: config.layout,
                textBuilder: (v) => _layoutLabel(v, zh),
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(layout: value)),
              ),
              ListItem<FloatingWindowTheme>.options(
                title: Text(zh ? '背景材质' : 'Material'),
                options: FloatingWindowTheme.values,
                value: config.theme,
                textBuilder: (v) => _themeLabel(v, zh),
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(theme: value)),
              ),
              _SliderItem(
                title: zh ? '窗口大小' : 'Window Size',
                valueText: '${config.scale}%',
                min: 75,
                max: 145,
                divisions: 14,
                value: config.scale.toDouble(),
                onChanged: (v) =>
                    notifier.update((s) => s.copyWith(scale: v.round())),
              ),
              _SliderItem(
                title: zh ? '不透明度' : 'Opacity',
                valueText: '${config.opacity}%',
                min: 30,
                max: 100,
                divisions: 14,
                value: config.opacity.toDouble(),
                onChanged: (v) =>
                    notifier.update((s) => s.copyWith(opacity: v.round())),
              ),
            ],
          ),
          generateSection(
            title: zh ? '位置与交互' : 'Position & Behavior',
            items: [
              ListItem.toggle(
                title: Text(
                  zh ? '双击唤出主窗口' : 'Double-click to Show Main Window',
                ),
                subtitle: Text(
                  zh
                      ? '双击悬浮窗快速打开或前置 FlClash'
                      : 'Double-click the overlay to bring FlClash to front',
                ),
                value: config.doubleClickOpen,
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(doubleClickOpen: value)),
              ),
              ListItem.toggle(
                title: Text(zh ? '锁定悬浮窗' : 'Lock Position & Size'),
                subtitle: Text(
                  zh
                      ? '固定当前位置和大小，防止误操作'
                      : 'Prevent accidental dragging or resizing',
                ),
                value: config.locked,
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(locked: value)),
              ),
              ListItem.toggle(
                title: Text(zh ? '锁定时允许鼠标穿透' : 'Click-through When Locked'),
                subtitle: Text(
                  zh
                      ? '点击直接穿透到底层应用，可在本页关闭锁定以恢复交互'
                      : 'Mouse clicks pass through to apps behind; unlock here anytime',
                ),
                value: config.clickThrough,
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(clickThrough: value)),
              ),
              ListItem.toggle(
                title: Text(zh ? '边缘自动磁吸' : 'Snap to Screen Edges'),
                value: config.snapToEdge,
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(snapToEdge: value)),
              ),
              ListItem(
                title: Text(zh ? '重置悬浮窗位置' : 'Reset Position'),
                subtitle: Text(
                  zh ? '将悬浮窗移回屏幕右上角默认位置' : 'Move back to top-right corner',
                ),
                onTap: notifier.resetPosition,
              ),
            ],
          ),
          generateSection(
            title: zh ? '自定义显示项' : 'Visible Metrics',
            items: [
              ListItem.toggle(
                title: Text(
                  zh ? '上下行实时速度' : 'Real-time Upload / Download Speed',
                ),
                value: config.showSpeed,
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(showSpeed: value)),
              ),
              ListItem.toggle(
                title: Text(zh ? '全部累计流量（↑ / ↓）' : 'Total Traffic (Up / Down)'),
                subtitle: Text(
                  zh
                      ? '包含 TUN 虚拟网卡下的直连与代理总流量'
                      : 'Combined direct and proxied traffic under TUN',
                ),
                value: config.showTotal,
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(showTotal: value)),
              ),
              ListItem.toggle(
                title: Text(zh ? '代理累计流量' : 'Proxied Cumulative Traffic'),
                subtitle: Text(
                  zh
                      ? '仅统计走代理节点的累计流量（不含直连）'
                      : 'Only traffic routed through proxy nodes',
                ),
                value: config.showProxyTotal,
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(showProxyTotal: value)),
              ),
              ListItem.toggle(
                title: Text(zh ? '实时网速波形' : 'Live Speed Sparkline'),
                value: config.showSparkline,
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(showSparkline: value)),
              ),
              ListItem.toggle(
                title: Text(zh ? 'TUN 虚拟网卡状态' : 'TUN Status Badge'),
                value: config.showTun,
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(showTun: value)),
              ),
              ListItem.toggle(
                title: Text(zh ? '当前代理节点' : 'Active Proxy Node'),
                value: config.showNode,
                onChanged: (value) =>
                    notifier.update((s) => s.copyWith(showNode: value)),
              ),
            ],
            last: true,
          ),
        ],
      ),
    );
  }
}

class _SliderItem extends StatelessWidget {
  const _SliderItem({
    required this.title,
    required this.valueText,
    required this.min,
    required this.max,
    required this.divisions,
    required this.value,
    required this.onChanged,
  });

  final String title;
  final String valueText;
  final double min;
  final double max;
  final int divisions;
  final double value;
  final ValueChanged<double> onChanged;

  @override
  Widget build(BuildContext context) {
    final colorScheme = context.colorScheme;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 4,
        children: [
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: [
              Text(title, style: AppTextStyle.body.of(context)),
              Text(
                valueText,
                style: AppTextStyle.subheadline
                    .of(context, emphasized: true)
                    .copyWith(
                      color: colorScheme.onSurfaceVariant,
                      fontFeatures: const [FontFeature.tabularFigures()],
                    ),
              ),
            ],
          ),
          Slider(
            min: min,
            max: max,
            divisions: divisions,
            value: value.clamp(min, max),
            label: valueText,
            onChanged: onChanged,
          ),
        ],
      ),
    );
  }
}
