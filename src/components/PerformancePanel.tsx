import { Box, Button, Paper, Stack, Switch, Tooltip, Typography } from '@mui/material';
import { SaveAlt as SaveIcon } from '@mui/icons-material';
import { MetricChart } from './MetricChart';
import type { MetricLine } from './MetricChart';
import type { OverlayPosition, PerfDataPoint } from '../types/app';

interface PerformancePanelProps {
  history: PerfDataPoint[];
  exportingReport: boolean;
  overlayEnabled: boolean;
  overlayPosition: OverlayPosition;
  onExportReport: () => void;
  onToggleOverlay: (enabled: boolean) => void;
  onChangeOverlayPosition: (position: OverlayPosition) => void;
}

interface ChartSection {
  title: string;
  unit: string;
  tooltipFormatter: (value: unknown) => string;
  lines: readonly MetricLine[];
}

const chartLegendItems: ReadonlyArray<{ name: string; color: string }> = [
  { name: 'SGuard64', color: '#f44336' },
  { name: 'SGuardSvc64', color: '#ff9800' },
  { name: 'ACE-Tray', color: '#42a5f5' },
  { name: 'ACE-Service64', color: '#ab47bc' },
];

const chartSections: ChartSection[] = [
  {
    title: 'CPU（%）',
    unit: '%',
    tooltipFormatter: (value: unknown) => `${value}%`,
    lines: [
      { dataKey: 'sguard_cpu', name: 'SGuard64', stroke: '#f44336' },
      { dataKey: 'sguardsvc_cpu', name: 'SGuardSvc64', stroke: '#ff9800' },
      { dataKey: 'acetray_cpu', name: 'ACE-Tray', stroke: '#42a5f5' },
      { dataKey: 'aceservice_cpu', name: 'ACE-Service64', stroke: '#ab47bc' },
    ],
  },
  {
    title: '内存 (MB)',
    unit: 'MB',
    tooltipFormatter: (value: unknown) => `${value} MB`,
    lines: [
      { dataKey: 'sguard_mem', name: 'SGuard64', stroke: '#f44336' },
      { dataKey: 'sguardsvc_mem', name: 'SGuardSvc64', stroke: '#ff9800' },
      { dataKey: 'acetray_mem', name: 'ACE-Tray', stroke: '#42a5f5' },
      { dataKey: 'aceservice_mem', name: 'ACE-Service64', stroke: '#ab47bc' },
    ],
  },
  {
    title: 'I/O (KB/s)',
    unit: 'KB',
    tooltipFormatter: (value: unknown) => `${value} KB/s`,
    lines: [
      { dataKey: 'sguard_io', name: 'SGuard64', stroke: '#f44336' },
      { dataKey: 'sguardsvc_io', name: 'SGuardSvc64', stroke: '#ff9800' },
      { dataKey: 'acetray_io', name: 'ACE-Tray', stroke: '#42a5f5' },
      { dataKey: 'aceservice_io', name: 'ACE-Service64', stroke: '#ab47bc' },
    ],
  },
];

export function PerformancePanel({
  history,
  exportingReport,
  overlayEnabled,
  overlayPosition,
  onExportReport,
  onToggleOverlay,
  onChangeOverlayPosition,
}: PerformancePanelProps) {
  const nextPosition: OverlayPosition = overlayPosition === 'top-left' ? 'top-right' : 'top-left';

  return (
    <Paper elevation={2} sx={{ p: 1.5, flex: 2, minWidth: 0, maxWidth: '100%' }}>
      <Box display="flex" justifyContent="space-between" alignItems="center" sx={{ mb: 0.5, gap: 1 }}>
        <Typography variant="subtitle1" sx={{ fontWeight: 600, whiteSpace: 'nowrap' }}>
          ACE实时监控
        </Typography>
        <Stack direction="row" spacing={0.8} alignItems="center" flexWrap="wrap">
          <Tooltip
            title="在无边框/窗口化游戏左上或右上角显示无背景实时占用（Alt+Shift+O 快捷开关，独占全屏下不可见）"
            placement="bottom"
            arrow
          >
            <Stack direction="row" spacing={0.25} alignItems="center" sx={{ cursor: 'help' }}>
              <Typography variant="caption" color="text.secondary" sx={{ fontSize: '0.7rem', whiteSpace: 'nowrap' }}>
                悬浮窗
              </Typography>
              <Switch
                size="small"
                checked={overlayEnabled}
                onChange={(event) => onToggleOverlay(event.target.checked)}
                color="primary"
              />
            </Stack>
          </Tooltip>
          <Tooltip title="点击切换悬浮窗显示在屏幕左上角或右上角" placement="bottom" arrow>
            <Button
              variant="outlined"
              size="small"
              onClick={() => onChangeOverlayPosition(nextPosition)}
              sx={{ fontSize: '0.7rem', py: 0.2, px: 0.8, minWidth: 'auto', whiteSpace: 'nowrap' }}
            >
              {overlayPosition === 'top-left' ? '左上角' : '右上角'}
            </Button>
          </Tooltip>
          <Button
            variant="outlined"
            size="small"
            startIcon={<SaveIcon />}
            onClick={onExportReport}
            disabled={exportingReport || history.length === 0}
            sx={{ fontSize: '0.7rem', py: 0.2, whiteSpace: 'nowrap' }}
          >
            {exportingReport ? '生成中...' : '导出报告到桌面'}
          </Button>
        </Stack>
      </Box>
      <Box sx={{ display: 'flex', flexDirection: 'column', gap: 0.3 }}>
        {chartSections.map((section) => (
          <MetricChart
            key={section.title}
            title={section.title}
            data={history}
            unit={section.unit}
            tooltipFormatter={section.tooltipFormatter}
            lines={section.lines}
          />
        ))}
      </Box>
      <Box
        sx={{
          display: 'flex',
          justifyContent: 'center',
          alignItems: 'center',
          flexWrap: 'wrap',
          gap: 1.2,
          pt: 0.3,
        }}
      >
        {chartLegendItems.map((item) => (
          <Box key={item.name} sx={{ display: 'flex', alignItems: 'center', gap: 0.4 }}>
            <Box sx={{ width: 14, height: 3, borderRadius: 1, bgcolor: item.color }} />
            <Typography variant="caption" sx={{ lineHeight: 1 }}>
              {item.name}
            </Typography>
          </Box>
        ))}
      </Box>
    </Paper>
  );
}
