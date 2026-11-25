import { useEffect, useState } from 'react';
import {
  Alert,
  Box,
  Button,
  Checkbox,
  Dialog,
  DialogActions,
  DialogContent,
  DialogTitle,
  Divider,
  FormControlLabel,
  MenuItem,
  Stack,
  TextField,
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
  { value: 'NVIDIA GeForce GTX 750 Ti', label: 'GTX 750 Ti（最低，画质降得最多）' },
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
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [choice, setChoice] = useState(presets[0].value);
  const [customName, setCustomName] = useState('');
  const [cacheInfo, setCacheInfo] = useState<ShaderCacheInfo | null>(null);
  const [includeCache, setIncludeCache] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);

  const load = async () => {
    const [list, cache] = await Promise.all([
      listGpuAdapters().catch(() => [] as GpuAdapter[]),
      getShaderCacheInfo().catch(() => null),
    ]);
    setAdapters(list);
    setCacheInfo(cache);
    setSelectedIndex((index) => (index < list.length ? index : 0));
  };

  useEffect(() => {
    if (!open) {
      return;
    }
    setNotice(null);
    setConfirming(false);
    void load();
  }, [open]);

  const adapter = adapters[selectedIndex];
  const targetName = choice === CUSTOM ? customName.trim() : choice;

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

      setNotice({
        severity: 'success',
        text: `${text}。重启电脑后生效；进游戏后把着色器质量和阴影质量设为低，并点一次“重新预热着色器”。`,
      });
      await load();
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
      setNotice({ severity: 'success', text: `${text}。重启电脑后恢复。` });
      await load();
    } catch (error) {
      setNotice({ severity: 'error', text: String(error) });
    } finally {
      setBusy(false);
    }
  };

  const cacheSize = cacheInfo ? (cacheInfo.total_bytes / 1024 / 1024).toFixed(0) : '0';
  const hasBackup = adapters.some((item) => item.spoofed);

  return (
    <Dialog open={open} onClose={onClose} maxWidth="sm" fullWidth>
      <DialogTitle>显卡型号</DialogTitle>
      <DialogContent dividers>
        <Stack spacing={1.5}>
          <Alert severity="warning">
            只修改系统显示的显卡名称，不改驱动和硬件 ID，不会有蓝屏风险。但修改是全局生效的：所有游戏都会把这张卡当成低端卡，可能强制降低画质，不玩的时候建议恢复。
          </Alert>

          {!isAdmin && (
            <Alert severity="info">需要以管理员身份运行才能修改，当前为普通权限。</Alert>
          )}

          <Box>
            <Typography variant="caption" color="text.secondary">
              当前显卡
            </Typography>
            {adapters.length === 0 ? (
              <Typography variant="body2" color="text.secondary">
                未检测到独立显卡
              </Typography>
            ) : (
              <Stack spacing={0.5} sx={{ mt: 0.5 }}>
                {adapters.map((item, index) => (
                  <Box
                    key={item.registry_path}
                    onClick={() => setSelectedIndex(index)}
                    sx={{
                      p: 1,
                      border: '1px solid',
                      borderColor: index === selectedIndex ? 'primary.main' : 'divider',
                      borderRadius: 1,
                      cursor: 'pointer',
                    }}
                  >
                    <Typography variant="body2">{item.name}</Typography>
                    <Typography variant="caption" color="text.secondary" noWrap title={item.instance_id}>
                      {item.instance_id}
                    </Typography>
                  </Box>
                ))}
              </Stack>
            )}
          </Box>

          <TextField
            select
            size="small"
            label="伪装成"
            value={choice}
            onChange={(event) => setChoice(event.target.value)}
            fullWidth
          >
            {presets.map((preset) => (
              <MenuItem key={preset.value} value={preset.value}>
                {preset.label}
              </MenuItem>
            ))}
            <MenuItem value={CUSTOM}>自定义…</MenuItem>
          </TextField>

          {choice === CUSTOM && (
            <TextField
              size="small"
              label="自定义型号名称"
              value={customName}
              onChange={(event) => setCustomName(event.target.value)}
              placeholder="例如 NVIDIA GeForce GTX 1050"
              inputProps={{ maxLength: 64 }}
              fullWidth
            />
          )}

          <Divider />

          <Box>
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
                  同时清理着色器缓存（可选，当前约 {cacheSize} MB）
                </Typography>
              }
            />
            <Typography variant="caption" color="text.secondary" component="p">
              改完显卡型号后游戏需要重新编译着色器，先清缓存可以避免沿用旧的编译结果。
            </Typography>
          </Box>

          {notice && <Alert severity={notice.severity}>{notice.text}</Alert>}
        </Stack>
      </DialogContent>

      <DialogActions sx={{ px: 3, pb: 2 }}>
        {hasBackup && (
          <Button onClick={() => void handleRestore()} disabled={busy || !isAdmin} color="inherit">
            恢复原始型号
          </Button>
        )}
        <Box sx={{ flex: 1 }} />
        <Button onClick={onClose}>关闭</Button>
        <Button
          variant={confirming ? 'contained' : 'outlined'}
          color={confirming ? 'warning' : 'primary'}
          onClick={() => void handleApply()}
          disabled={busy || !isAdmin || !adapter || !targetName}
        >
          {busy ? '处理中' : confirming ? '确认修改' : '应用修改'}
        </Button>
      </DialogActions>
    </Dialog>
  );
}
