import { useEffect, useState } from 'react';
import { InfoOutlined as InfoIcon, Restore as RestoreIcon } from '@mui/icons-material';
import {
  Alert,
  Box,
  Button,
  Checkbox,
  Chip,
  Dialog,
  DialogActions,
  DialogContent,
  DialogTitle,
  Divider,
  FormControlLabel,
  MenuItem,
  Paper,
  Stack,
  TextField,
  Tooltip,
  Typography,
} from '@mui/material';
import {
  applyGpuSpoof,
  cleanShaderCaches,
  getShaderCacheInfo,
  listGpuAdapters,
  restoreGpuNames,
} from '../../services/processControl';
import type { GpuAdapter, ShaderCacheInfo } from '../../types/app';

interface GpuSpoofDialogProps {
  open: boolean;
  onClose: () => void;
  isAdmin: boolean;
}

const CUSTOM = '__custom__';

const presets = [
  { value: 'NVIDIA GeForce GTX 750 Ti', label: 'GTX 750 Ti' },
  { value: 'NVIDIA GeForce GTX 1050 Ti', label: 'GTX 1050 Ti' },
  { value: 'NVIDIA GeForce GTX 1060 6GB', label: 'GTX 1060 6GB' },
  { value: 'NVIDIA GeForce GTX 1650', label: 'GTX 1650' },
];

interface Notice {
  severity: 'success' | 'error' | 'info';
  text: string;
}

export function GpuSpoofDialog({ open, onClose, isAdmin }: GpuSpoofDialogProps) {
  const [adapters, setAdapters] = useState<GpuAdapter[]>([]);
  const [selectedPath, setSelectedPath] = useState('');
  const [choice, setChoice] = useState(presets[0].value);
  const [customName, setCustomName] = useState('');
  const [cacheInfo, setCacheInfo] = useState<ShaderCacheInfo | null>(null);
  const [includeCache, setIncludeCache] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);

  const load = async (preferredPath?: string) => {
    const [list, cache] = await Promise.all([
      listGpuAdapters().catch(() => [] as GpuAdapter[]),
      getShaderCacheInfo().catch(() => null),
    ]);

    setAdapters(list);
    setCacheInfo(cache);

    const nextPath =
      [preferredPath, selectedPath].find(
        (path) => !!path && list.some((item) => item.registry_path === path),
      ) ??
      list[0]?.registry_path ??
      '';
    setSelectedPath(nextPath);

    const current = list.find((item) => item.registry_path === nextPath);
    if (current?.spoofed) {
      const preset = presets.find((item) => item.value === current.name);
      setChoice(preset ? preset.value : CUSTOM);
      setCustomName(preset ? '' : current.name);
    }
  };

  useEffect(() => {
    if (!open) {
      return;
    }

    setNotice(null);
    setConfirming(false);
    setChoice(presets[0].value);
    setCustomName('');
    void load();
  }, [open]);

  const adapter = adapters.find((item) => item.registry_path === selectedPath) ?? adapters[0];
  const targetName = choice === CUSTOM ? customName.trim() : choice;
  const cacheSize = cacheInfo
    ? `${(cacheInfo.total_bytes / 1024 / 1024).toFixed(0)} MB`
    : '未知';
  const spoofed = adapter?.spoofed ?? false;
  const hasBackup = adapters.some((item) => item.original_name !== null);

  const handleApply = async () => {
    if (!adapter || !targetName) {
      return;
    }

    if (!confirming) {
      setConfirming(true);
      return;
    }

    setConfirming(false);
    setBusy(true);
    setNotice(null);

    try {
      let text = await applyGpuSpoof(adapter.registry_path, targetName);

      if (includeCache) {
        const cleaned = await cleanShaderCaches();
        const freed = (cleaned.freed_bytes / 1024 / 1024).toFixed(0);
        text += `；已清理着色器缓存 ${freed} MB`;
      }

      setNotice({ severity: 'success', text });
      await load(adapter.registry_path);
    } catch (error) {
      setNotice({ severity: 'error', text: String(error) });
    } finally {
      setBusy(false);
    }
  };

  const handleRestore = async () => {
    setBusy(true);
    setNotice(null);

    try {
      const text = await restoreGpuNames();
      setNotice({ severity: 'success', text });
      await load(adapter?.registry_path);
    } catch (error) {
      setNotice({ severity: 'error', text: String(error) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog open={open} onClose={onClose} maxWidth="md" fullWidth>
      <DialogTitle sx={{ pb: 0.5 }}>
        <Box sx={{ display: 'flex', alignItems: 'center', gap: 0.5 }}>
          显卡型号修改
          <Tooltip
            arrow
            title="只改系统显示的型号名，不动驱动和硬件 ID，不会蓝屏。所有游戏都会把这张卡当低端卡，不玩时建议恢复。"
          >
            <InfoIcon sx={{ fontSize: 16, color: 'text.disabled', cursor: 'help' }} />
          </Tooltip>
        </Box>
        <Typography variant="caption" color="text.secondary" component="p" sx={{ mt: 0.5 }}>
          每个游戏在启动时会拿取系统显卡型号，低端卡信号会让游戏额外降低画面，以换取帧数提升＞﹏＜，可以随时恢复
        </Typography>
      </DialogTitle>

      <DialogContent dividers>
        <Stack spacing={1.5}>
          {!isAdmin && (
            <Alert severity="info">需要以管理员身份运行才能修改，当前是普通权限。</Alert>
          )}

          {notice && <Alert severity={notice.severity}>{notice.text}</Alert>}

          <Stack direction={{ xs: 'column', sm: 'row' }} spacing={1.5} alignItems="stretch">
            {/* 左：当前状态 + 恢复 */}
            <Paper
              variant="outlined"
              sx={{ flex: 1, minWidth: 0, p: 2, display: 'flex', flexDirection: 'column', gap: 1.25 }}
            >
              <Stack direction="row" alignItems="center" justifyContent="space-between">
                <Typography variant="overline" color="text.secondary" sx={{ lineHeight: 1.5 }}>
                  当前状态
                </Typography>
                <Chip
                  size="small"
                  color={spoofed ? 'warning' : 'success'}
                  variant={spoofed ? 'filled' : 'outlined'}
                  label={spoofed ? '已伪装' : '未修改'}
                />
              </Stack>

              {adapters.length === 0 ? (
                <Typography variant="body2" color="text.secondary" sx={{ my: 2 }}>
                  未检测到独立显卡
                </Typography>
              ) : (
                <>
                  {adapters.length > 1 && (
                    <TextField
                      select
                      size="small"
                      fullWidth
                      label="显卡"
                      value={selectedPath}
                      onChange={(event) => {
                        setSelectedPath(event.target.value);
                        setConfirming(false);
                      }}
                    >
                      {adapters.map((item) => (
                        <MenuItem key={item.registry_path} value={item.registry_path}>
                          {item.name}
                        </MenuItem>
                      ))}
                    </TextField>
                  )}

                  <Box>
                    <Typography variant="caption" color="text.secondary">
                      当前显示的型号
                    </Typography>
                    <Typography variant="h6" sx={{ mt: 0.25, lineHeight: 1.35 }}>
                      {adapter?.name}
                    </Typography>
                  </Box>

                  {spoofed && adapter?.original_name && (
                    <Box sx={{ p: 1, borderRadius: 1, bgcolor: 'action.hover' }}>
                      <Typography variant="caption" color="text.secondary">
                        原始型号
                      </Typography>
                      <Typography variant="body2">{adapter.original_name}</Typography>
                    </Box>
                  )}

                  <Box sx={{ flex: 1 }} />

                  <Tooltip
                    arrow
                    placement="top"
                    title={hasBackup ? '写回原始型号，开游戏前恢复' : '现在没有可恢复的备份'}
                  >
                    <Box component="span" sx={{ display: 'block' }}>
                      <Button
                        fullWidth
                        variant="outlined"
                        color="warning"
                        startIcon={<RestoreIcon />}
                        onClick={() => void handleRestore()}
                        disabled={busy || !isAdmin || !hasBackup}
                      >
                        {busy ? '处理中…' : '恢复原始型号'}
                      </Button>
                    </Box>
                  </Tooltip>
                </>
              )}
            </Paper>

            {/* 右：修改 + 应用 */}
            <Paper
              variant="outlined"
              sx={{ flex: 1, minWidth: 0, p: 2, display: 'flex', flexDirection: 'column', gap: 1.25 }}
            >
              <Typography variant="overline" color="text.secondary" sx={{ lineHeight: 1.5 }}>
                修改
              </Typography>

              <Box>
                <Stack direction="row" alignItems="center" spacing={0.5} sx={{ mb: 0.5 }}>
                  <Typography variant="caption" color="text.secondary">
                    伪装成
                  </Typography>
                  <Tooltip
                    arrow
                    placement="top"
                    title="游戏按型号判断档位，会主动降低着色器、阴影和植被密度，画面会变糙，帧数一般提升 10-20%。三角洲行动实测有效。"
                  >
                    <InfoIcon sx={{ fontSize: 14, color: 'text.disabled', cursor: 'help' }} />
                  </Tooltip>
                </Stack>

                <TextField
                  select
                  size="small"
                  fullWidth
                  value={choice}
                  onChange={(event) => {
                    setChoice(event.target.value);
                    setConfirming(false);
                  }}
                  disabled={adapters.length === 0}
                >
                  {presets.map((preset) => (
                    <MenuItem key={preset.value} value={preset.value}>
                      {preset.label}
                    </MenuItem>
                  ))}
                  <MenuItem value={CUSTOM}>自定义…</MenuItem>
                </TextField>
              </Box>

              {choice === CUSTOM && (
                <TextField
                  size="small"
                  fullWidth
                  label="型号名称"
                  placeholder="例如 NVIDIA GeForce GTX 1050"
                  value={customName}
                  onChange={(event) => {
                    setCustomName(event.target.value);
                    setConfirming(false);
                  }}
                  inputProps={{ maxLength: 64 }}
                />
              )}

              <Divider />

              <Tooltip
                arrow
                placement="top"
                title="换档后游戏要重新编译着色器，清掉旧缓存可以避免沿用旧结果"
              >
                <FormControlLabel
                  control={
                    <Checkbox
                      size="small"
                      checked={includeCache}
                      onChange={(event) => setIncludeCache(event.target.checked)}
                    />
                  }
                  label={
                    <Typography variant="body2">
                      同时清理着色器缓存（{cacheSize}）
                    </Typography>
                  }
                />
              </Tooltip>

              <Box sx={{ flex: 1 }} />

              <Tooltip
                arrow
                placement="top"
                title="开游戏前改好，进游戏后把着色器质量、阴影质量设为低，重新预热着色器后再重启游戏"
              >
                <Box component="span" sx={{ display: 'block' }}>
                  <Button
                    fullWidth
                    variant="contained"
                    color={confirming ? 'warning' : 'primary'}
                    onClick={() => void handleApply()}
                    disabled={busy || !isAdmin || !adapter || !targetName}
                  >
                    {busy ? '处理中…' : confirming ? '确认修改' : '应用修改'}
                  </Button>
                </Box>
              </Tooltip>
              {confirming && (
                <Typography variant="caption" color="warning.main" component="p">
                  再点一次确认
                </Typography>
              )}
            </Paper>
          </Stack>
        </Stack>
      </DialogContent>

      <DialogActions sx={{ px: 3, pb: 2 }}>
        <Button onClick={onClose}>关闭</Button>
      </DialogActions>
    </Dialog>
  );
}
