import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { openUrl } from '@tauri-apps/plugin-opener';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Box, Container, CssBaseline, ThemeProvider } from '@mui/material';
import { AppHeader } from './components/AppHeader';
import { AffinityCoreDialog } from './components/dialogs/AffinityCoreDialog';
import { FetchErrorSnackbar } from './components/FetchErrorSnackbar';
import { LogPanel } from './components/LogPanel';
import { MemoryCleanCard } from './components/MemoryCleanCard';
import { PassiveActionsCard } from './components/PassiveActionsCard';
import { PerformancePanel } from './components/PerformancePanel';
import { RestrictionControlCard } from './components/RestrictionControlCard';
import { SystemInfoCard } from './components/SystemInfoCard';
import { AnnouncementsDialog } from './components/dialogs/AnnouncementsDialog';
import { AceInspectionDialog } from './components/dialogs/AceInspectionDialog';
import { GpuSpoofDialog } from './components/dialogs/GpuSpoofDialog';
import { RiskSettingDialog } from './components/dialogs/RiskSettingDialog';
import { UpdateDialog } from './components/dialogs/UpdateDialog';
import { APP_VERSION } from './constants';
import { useInitialData } from './services/api';
import {
  buildPerformancePoint,
  checkAutoStartStatus,
  checkRegistryPriorityCommand,
  cleanMemoryAndTemp,
  executeTextCommand,
  gameOptimizationActions,
  getMemoryCleanStatus,
  getProcessPerformance,
  getSystemInfo,
  hasAceProcess,
  lowerAcePriorityCommand,
  resetRegistryPriorityCommand,
  restrictProcesses,
  setAutoStartState,
  setOverlayConfig,
  syncTrayState,
  type IoSampleMap,
  type LoggedCommandDefinition,
} from './services/processControl';
import { savePerformanceReport } from './services/report';
import { darkTheme, lightTheme } from './theme/appTheme';
import type {
  LogEntry,
  MemoryCleanStatus,
  OverlayConfig,
  OverlayPosition,
  PerfDataPoint,
  ProcessPerformance,
  ProcessStatus,
  RestrictionSettingKey,
  RestrictionSettings,
  SystemInfo,
} from './types/app';
import { storage } from './utils/storage';

const maxVisibleHistoryPoints = 360;
const STARTUP_UPDATE_POPUP_WINDOW_MS = 2 * 60 * 1000;
const restrictionSettingKeys: RestrictionSettingKey[] = [
  'enableCpuAffinity',
  'enableProcessPriority',
  'enableEfficiencyMode',
  'enableIoPriority',
  'enableMemoryPriority',
  'autoRestrict',
];

// 风险相对较大的两项：开启前需二次确认；旧版本中已开启的在升级时强制关闭
const riskySettingLabels: Partial<Record<RestrictionSettingKey, string>> = {
  enableIoPriority: 'I/O优先级',
  enableMemoryPriority: '内存优先级',
};

function App() {
  const [isMonitoring, setIsMonitoring] = useState(false);
  const [targetCores, setTargetCores] = useState<number[]>([]);
  const [processStatus, setProcessStatus] = useState<ProcessStatus | null>(null);
  const [logs, setLogs] = useState<LogEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [darkMode, setDarkMode] = useState(() => storage.getChoices().darkMode ?? true);
  const [overlayEnabled, setOverlayEnabled] = useState(
    () => storage.getChoices().overlayEnabled ?? false,
  );
  const [overlayPosition, setOverlayPosition] = useState<OverlayPosition>(() =>
    storage.getChoices().overlayPosition === 'top-right' ? 'top-right' : 'top-left',
  );
  const [systemInfo, setSystemInfo] = useState<SystemInfo | null>(null);
  const [performance, setPerformance] = useState<ProcessPerformance[]>([]);
  const [perfHistory, setPerfHistory] = useState<PerfDataPoint[]>([]);
  const [enableCpuAffinity, setEnableCpuAffinity] = useState(true);
  const [enableProcessPriority, setEnableProcessPriority] = useState(true);
  const [enableEfficiencyMode, setEnableEfficiencyMode] = useState(false);
  const [enableIoPriority, setEnableIoPriority] = useState(false);
  const [enableMemoryPriority, setEnableMemoryPriority] = useState(false);
  const [autoStartEnabled, setAutoStartEnabled] = useState(false);
  const [autoRestrict, setAutoRestrict] = useState(false);
  const [hasAutoRestricted, setHasAutoRestricted] = useState(false);
  const [showAnnouncements, setShowAnnouncements] = useState(false);
  const [showUpdateDialog, setShowUpdateDialog] = useState(false);
  const [showAffinityDialog, setShowAffinityDialog] = useState(false);
  const [showAceInspection, setShowAceInspection] = useState(false);
  const [showGpuSpoof, setShowGpuSpoof] = useState(false);
  const [pendingRiskSetting, setPendingRiskSetting] = useState<RestrictionSettingKey | null>(null);
  const [affinityCores, setAffinityCores] = useState<number[]>([]);
  const [exportingReport, setExportingReport] = useState(false);
  const [memoryStatus, setMemoryStatus] = useState<MemoryCleanStatus | null>(null);
  const [cleaning, setCleaning] = useState(false);
  const [autoMemoryCleanOnGameStart, setAutoMemoryCleanOnGameStart] = useState(false);
  const [autoMemoryCleanThreshold, setAutoMemoryCleanThreshold] = useState<number | null>(null);
  const lastThresholdCleanRef = useRef(0);
  const prevIoSamplesRef = useRef<IoSampleMap>(new Map());
  const prevTargetPidsRef = useRef<Set<number>>(new Set());
  const prevCleanPidsRef = useRef<Set<number>>(new Set());
  const appStartedAtRef = useRef(Date.now());
  const hasAutoPromptedUpdateRef = useRef(false);

  const gameProcesses = performance.map((process) => process.name.replace(/\.exe$/i, ''));
  const {
    announcements,
    latestVersion,
    hasUpdate,
    fetchError,
    loading: checkingVersion,
    refresh,
  } = useInitialData(APP_VERSION);

  const latestAnnouncementStamp = announcements.reduce<string>(
    (latest, announcement) => (announcement.created_at > latest ? announcement.created_at : latest),
    '',
  );
  const currentAnnouncementsKey = latestAnnouncementStamp
    ? `${APP_VERSION}|${latestAnnouncementStamp}`
    : '';
  const [announcementsSeenKey, setAnnouncementsSeenKey] = useState(
    () => storage.getChoices().announcementsSeenKey ?? '',
  );
  const hasUnseenAnnouncements =
    currentAnnouncementsKey !== '' && announcementsSeenKey !== currentAnnouncementsKey;

  const openAnnouncements = useCallback(() => {
    setShowAnnouncements(true);
    if (currentAnnouncementsKey) {
      setAnnouncementsSeenKey(currentAnnouncementsKey);
      storage.saveChoices({ announcementsSeenKey: currentAnnouncementsKey });
    }
  }, [currentAnnouncementsKey]);
  const restrictionSettingSetters: Record<RestrictionSettingKey, (checked: boolean) => void> = {
    enableCpuAffinity: setEnableCpuAffinity,
    enableProcessPriority: setEnableProcessPriority,
    enableEfficiencyMode: setEnableEfficiencyMode,
    enableIoPriority: setEnableIoPriority,
    enableMemoryPriority: setEnableMemoryPriority,
    autoRestrict: setAutoRestrict,
  };

  const addLog = useCallback((message: string) => {
    const entry: LogEntry = {
      id: Date.now() + Math.random(),
      timestamp: new Date().toLocaleTimeString(),
      message,
    };

    setLogs((previousLogs) => [...previousLogs, entry]);
  }, []);

  const executeProcessRestriction = useCallback(async () => {
    try {
      addLog('进程优化开始b（￣▽￣）d　');
      setLoading(true);

      const result = await restrictProcesses({
        enableCpuAffinity,
        enableProcessPriority,
        enableEfficiencyMode,
        enableIoPriority,
        enableMemoryPriority,
        affinityCores,
      });

      setProcessStatus(result);
      setTargetCores(result.target_cores);
      addLog(result.message);
    } catch (error) {
      addLog(`执行失败: ${error}`);
      console.error('执行进程限制失败/(ㄒoㄒ)/~~', error);
    } finally {
      setLoading(false);
    }
  }, [
    addLog,
    enableCpuAffinity,
    enableProcessPriority,
    enableEfficiencyMode,
    enableIoPriority,
    enableMemoryPriority,
    affinityCores,
  ]);

  const executeOnce = useCallback(async () => {
    const enabledModes = [
      enableCpuAffinity ? 'CPU亲和性' : null,
      enableProcessPriority ? '进程优先级' : null,
      enableEfficiencyMode ? '效率模式' : null,
      enableIoPriority ? 'I/O优先级' : null,
      enableMemoryPriority ? '内存优先级' : null,
    ].filter(Boolean).join('+') || '标准模式';

    setIsMonitoring(true);
    addLog(`执行进程优化 (${enabledModes})`);

    try {
      await executeProcessRestriction();
    } finally {
      setIsMonitoring(false);
    }
  }, [
    addLog,
    enableCpuAffinity,
    enableProcessPriority,
    enableEfficiencyMode,
    enableIoPriority,
    enableMemoryPriority,
    executeProcessRestriction,
  ]);

  const fetchSystemInfo = useCallback(async () => {
    try {
      const info = await getSystemInfo();

      setSystemInfo(info);
      setTargetCores([info.cpu_logical_cores - 1]);
      addLog(`系统信息已加载: ${info.os_name} ${info.os_version}`);
      addLog(`CPU: ${info.cpu_model}`);
      addLog(`核心: ${info.cpu_cores}物理/${info.cpu_logical_cores}逻辑`);
      addLog(`内存: ${info.total_memory_gb.toFixed(2)} GB`);
      addLog(`WebView2环境: ${info.webview2_env}`);

      if (!info.is_admin) {
        addLog('小春未以管理员权限运行，部分功能可能受限');
      } else {
        addLog('小春已获取管理员权限，正在降低ACE占用');
      }
    } catch (error) {
      addLog(`获取系统信息失败: ${error}`);
    }
  }, [addLog]);

  const fetchPerformance = useCallback(async () => {
    try {
      const currentPerformance = await getProcessPerformance();

      setPerformance(currentPerformance);

      const point = buildPerformancePoint(currentPerformance, prevIoSamplesRef.current);

      setPerfHistory((previousHistory) => [...previousHistory, point]);
    } catch (error) {
      console.error('获取性能数据失败:', error);
    }
  }, []);

  const fetchMemoryStatus = useCallback(async () => {
    try {
      const status = await getMemoryCleanStatus();
      setMemoryStatus(status);
    } catch (error) {
      console.error('获取内存状态失败:', error);
    }
  }, []);

  const performCleanup = useCallback(async () => {
    if (cleaning) return;
    setCleaning(true);
    addLog('开始清理内存...');
    try {
      const result = await cleanMemoryAndTemp();
      result.messages.forEach((message) => addLog(message));
      addLog(`清理完成，释放内存 ${result.memory_freed_mb.toFixed(1)} MB`);
      await fetchMemoryStatus();
    } catch (error) {
      addLog(`内存清理失败: ${error}`);
    } finally {
      setCleaning(false);
    }
  }, [addLog, cleaning, fetchMemoryStatus]);

  const checkAutoStart = useCallback(async () => {    try {
      const enabled = await checkAutoStartStatus();
      setAutoStartEnabled(enabled);
    } catch (error) {
      console.error('检查自启动状态失败:', error);
    }
  }, []);

  const toggleAutoStartup = useCallback(async () => {
    try {
      const nextState = !autoStartEnabled;

      const message = await setAutoStartState(nextState);
      addLog(message);
      await checkAutoStart();
    } catch (error) {
      addLog(`切换自启动失败: ${error}`);
      console.error('切换自启动失败:', error);
    }
  }, [autoStartEnabled, addLog, checkAutoStart]);

  const runLoggedCommand = useCallback(async ({
    command,
    startMessage,
    successMessage,
    errorMessage,
  }: LoggedCommandDefinition) => {
    try {
      setLoading(true);
      addLog(startMessage);

      const outputLines = await executeTextCommand({
        command,
        startMessage,
        successMessage,
        errorMessage,
      });

      addLog(successMessage);
      outputLines.forEach((line) => addLog(line));
    } catch (error) {
      addLog(`${errorMessage}: ${error}`);
      console.error(errorMessage, error);
    } finally {
      setLoading(false);
    }
  }, [addLog]);

  const lowerAcePriority = useCallback(async () => {
    await runLoggedCommand(lowerAcePriorityCommand);
  }, [runLoggedCommand]);

  const checkRegistryPriority = useCallback(async () => {
    await runLoggedCommand(checkRegistryPriorityCommand);
  }, [runLoggedCommand]);

  const resetRegistryPriority = useCallback(async () => {
    await runLoggedCommand(resetRegistryPriorityCommand);
  }, [runLoggedCommand]);

  const generateReport = useCallback(async () => {
    if (perfHistory.length === 0) {
      addLog('没有性能数据可导出');
      return;
    }

    setExportingReport(true);
    addLog('正在生成性能报告...');

    try {
      const savedPath = await savePerformanceReport({
        data: perfHistory,
        systemInfo,
      });

      addLog(`报告已保存: ${savedPath}`);
    } catch (error) {
      addLog(`生成报告失败: ${error}`);
    } finally {
      setExportingReport(false);
    }
  }, [addLog, perfHistory, systemInfo]);

  useEffect(() => {
    addLog('FuckACE已启动，开始法克ACE');
    void fetchSystemInfo();
    void checkAutoStart();
    void fetchMemoryStatus();

    const perfInterval = setInterval(() => {
      void fetchPerformance();
    }, 5000);

    const memoryStatusInterval = setInterval(() => {
      void fetchMemoryStatus();
    }, 5000);

    return () => {
      clearInterval(perfInterval);
      clearInterval(memoryStatusInterval);
    };
  }, [addLog, checkAutoStart, fetchMemoryStatus, fetchPerformance, fetchSystemInfo]);

  useEffect(() => {
    const cachedChoices = storage.getChoices() as ReturnType<typeof storage.getChoices> & {
      autoMemoryCleanOnGameStart?: boolean;
    };

    // 一次性迁移：旧版本中已开启的 I/O 优先级、内存优先级统一关闭，之后由用户确认后再开启
    if (cachedChoices.riskySwitchesMigrated !== true) {
      cachedChoices.enableIoPriority = false;
      cachedChoices.enableMemoryPriority = false;
      storage.saveChoices({
        enableIoPriority: false,
        enableMemoryPriority: false,
        riskySwitchesMigrated: true,
      });
    }

    if (!cachedChoices.rememberChoices) {
      return;
    }

    restrictionSettingKeys.forEach((key) => {
      const value = cachedChoices[key];

      if (value !== undefined) {
        restrictionSettingSetters[key](value);
      }
    });

    if (typeof cachedChoices.autoMemoryCleanOnGameStart==='boolean'){
      setAutoMemoryCleanOnGameStart(cachedChoices.autoMemoryCleanOnGameStart);
    }

    if (typeof cachedChoices.autoMemoryCleanThreshold === 'number') {
      setAutoMemoryCleanThreshold(cachedChoices.autoMemoryCleanThreshold);
    }

    if (Array.isArray(cachedChoices.affinityCores)) {
      setAffinityCores(cachedChoices.affinityCores);
    }
  }, []);

  useEffect(() => {
    storage.saveChoices({
      enableCpuAffinity,
      enableProcessPriority,
      enableEfficiencyMode,
      enableIoPriority,
      enableMemoryPriority,
      autoRestrict,
      autoMemoryCleanOnGameStart,
      rememberChoices: true,
      autoMemoryCleanThreshold,
      affinityCores,
      darkMode,
      overlayEnabled,
      overlayPosition,
    } as Parameters<typeof storage.saveChoices>[0] & {
      autoMemoryCleanOnGameStart: boolean;
    });
  }, [
    enableCpuAffinity,
    enableProcessPriority,
    enableEfficiencyMode,
    enableIoPriority,
    enableMemoryPriority,
    autoRestrict,
    autoMemoryCleanOnGameStart,
    autoMemoryCleanThreshold,
    affinityCores,
    darkMode,
    overlayEnabled,
    overlayPosition,
  ]);

  useEffect(() => {
    const cached = storage.getChoices();
    const initialEnabled = cached.overlayEnabled ?? false;
    const initialPosition: OverlayPosition =
      cached.overlayPosition === 'top-right' ? 'top-right' : 'top-left';
    void setOverlayConfig(initialEnabled, initialPosition).catch((error) => {
      console.error('初始化监控悬浮窗状态失败:', error);
    });
  }, []);

  useEffect(() => {
    if (!autoRestrict || !systemInfo?.is_admin) {
      return;
    }

    // 以进程 PID 增量为触发条件：常驻的 ACE-Tray 只在首次触发一次；
    // 之后游戏拉起的 ACE-Service64/SGuard 等新进程出现时，再次自动限制
    const currentPids = new Set(performance.map((process) => process.pid));
    const hasNewProcess = [...currentPids].some((pid) => !prevTargetPidsRef.current.has(pid));
    prevTargetPidsRef.current = currentPids;

    if (hasNewProcess && currentPids.size > 0) {
      setHasAutoRestricted(true);
      addLog('检测到ACE进程，自动执行主动优化...');
      void executeProcessRestriction();
    }
  }, [
    addLog,
    autoRestrict,
    executeProcessRestriction,
    performance,
    systemInfo,
  ]);

  // 自动内存清理：以 PID 增量为触发条件（与自动限制同一思路）。
  // 预启动常驻进程不会反复触发，游戏新拉起的 ACE 进程出现时清理一次
  useEffect(() => {
    if (!autoMemoryCleanOnGameStart || cleaning) {
      return;
    }

    const currentPids = new Set(performance.map((process) => process.pid));
    const hasNewProcess = [...currentPids].some((pid) => !prevCleanPidsRef.current.has(pid));
    prevCleanPidsRef.current = currentPids;

    if (hasNewProcess && currentPids.size > 0) {
      addLog('检测到ACE进程，自动执行一次内存清理...');
      void performCleanup();
    }
  }, [addLog, autoMemoryCleanOnGameStart, cleaning, performance, performCleanup]);

  useEffect(() => {
    if (hasAceProcess(performance)) {
      return;
    }

    if (hasAutoRestricted) {
      addLog('ACE进程已关闭');
    }
    setHasAutoRestricted(false);
  }, [addLog, hasAutoRestricted, performance]);

  useEffect(() => {
    if (autoMemoryCleanThreshold === null || !memoryStatus || cleaning) return;
    if (memoryStatus.memory_percent < autoMemoryCleanThreshold) return;

    const now = Date.now();
    const COOLDOWN_MS = 5 * 60 * 1000;
    if (now - lastThresholdCleanRef.current < COOLDOWN_MS) return;

    lastThresholdCleanRef.current = now;
    addLog(`内存占用 ${memoryStatus.memory_percent.toFixed(0)}% 超过阈值 ${autoMemoryCleanThreshold}%，自动清理...`);
    void performCleanup();
  }, [autoMemoryCleanThreshold, memoryStatus, cleaning, addLog, performCleanup]);

  useEffect(() => {
    if (!hasUpdate || hasAutoPromptedUpdateRef.current) return;
    hasAutoPromptedUpdateRef.current = true;

    const withinStartupWindow = Date.now() - appStartedAtRef.current <= STARTUP_UPDATE_POPUP_WINDOW_MS;

    // 仅在刚开机/刚启动的 2 分钟窗口期内主动唤醒主窗口提醒更新（无论当前是否已开游戏，
    // 方便未开自启、开游戏后手动打开 FuckACE 的用户第一时间看到更新）；
    // 超过 2 分钟进入日常后台运行后，定时轮询查到新版只亮顶部「更新」红点，绝不强弹抢焦点
    if (!withinStartupWindow) {
      if (latestVersion?.version) {
        addLog(`检测到新版本 v${latestVersion.version}，已静默在顶部「更新」按钮提示`);
      }
      return;
    }

    setShowUpdateDialog(true);
    const win = getCurrentWindow();
    void win.unminimize().catch(() => {});
    void win.show().catch(() => {});
    void win.setFocus().catch(() => {});
  }, [addLog, hasUpdate, latestVersion]);

  // 托盘右键菜单的动作转发：菜单由 Rust 侧持有，这里执行与前端的同一套逻辑
  useEffect(() => {
    const unlistenPromises = [
      listen('tray://restrict-now', () => {
        void executeOnce();
      }),
      listen('tray://clean-now', () => {
        void performCleanup();
      }),
      listen('tray://toggle-autorestrict', () => {
        setAutoRestrict((value) => !value);
      }),
      listen('tray://toggle-autostart', () => {
        void toggleAutoStartup();
      }),
    ];

    return () => {
      unlistenPromises.forEach((promise) => {
        void promise.then((unlisten) => unlisten());
      });
    };
  }, [executeOnce, performCleanup, toggleAutoStartup]);

  // 独立生命周期订阅：热键 Alt+Shift+O 或托盘切换悬浮窗时同步前端开关与缓存，不随其他业务状态重建解绑
  useEffect(() => {
    const unlistenPromise = listen<OverlayConfig>('overlay://state-changed', (event) => {
      setOverlayEnabled(event.payload.enabled);
      setOverlayPosition(event.payload.position);
    });

    return () => {
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  const trayStatusText = useMemo(() => {
    if (!hasAceProcess(performance)) {
      return 'ACE: 未运行';
    }

    const targets: Array<[boolean | undefined, boolean | undefined]> = [
      [processStatus?.sguard64_found, processStatus?.sguard64_restricted],
      [processStatus?.sguardsvc64_found, processStatus?.sguardsvc64_restricted],
      [processStatus?.ace_tray_found, processStatus?.ace_tray_restricted],
      [processStatus?.ace_service_found, processStatus?.ace_service_restricted],
    ];
    const foundTargets = targets.filter(([found]) => found);
    const allRestricted = foundTargets.length > 0 && foundTargets.every(([, restricted]) => restricted);

    return allRestricted ? 'ACE: 运行中 · 已优化' : 'ACE: 运行中 · 未优化';
  }, [performance, processStatus]);

  useEffect(() => {
    void syncTrayState(trayStatusText, autoRestrict, autoStartEnabled).catch((error) => {
      console.error('同步托盘状态失败:', error);
    });
  }, [trayStatusText, autoRestrict, autoStartEnabled]);

  const handleSettingChange = useCallback((key: RestrictionSettingKey, checked: boolean) => {
    // 高风险项开启前先弹确认框，关闭时直接生效
    if (checked && riskySettingLabels[key]) {
      setPendingRiskSetting(key);
      return;
    }

    restrictionSettingSetters[key](checked);
  }, [restrictionSettingSetters]);

  const confirmPendingRiskSetting = () => {
    if (!pendingRiskSetting) {
      return;
    }

    restrictionSettingSetters[pendingRiskSetting](true);
    setPendingRiskSetting(null);
  };

  const toggleDarkMode = () => {
    setDarkMode((currentValue) => !currentValue);
  };

  const handleToggleOverlay = useCallback(
    (enabled: boolean) => {
      setOverlayEnabled(enabled);
      void setOverlayConfig(enabled, overlayPosition).catch((error) => {
        console.error('切换监控悬浮窗失败:', error);
        addLog(`切换监控悬浮窗失败: ${error}`);
      });
    },
    [addLog, overlayPosition],
  );

  const handleChangeOverlayPosition = useCallback(
    (position: OverlayPosition) => {
      setOverlayPosition(position);
      void setOverlayConfig(overlayEnabled, position).catch((error) => {
        console.error('切换悬浮窗位置失败:', error);
        addLog(`切换悬浮窗位置失败: ${error}`);
      });
    },
    [addLog, overlayEnabled],
  );

  const openExternalLink = async (url: string) => {
    try {
      await openUrl(url);
    } catch (error) {
      console.error('opener插件打开链接失败:', error);

      try {
        const { open: shellOpen } = await import('@tauri-apps/plugin-shell');
        await shellOpen(url);
      } catch (shellError) {
        console.error('shell插件打开链接失败:', shellError);
        window.open(url, '_blank', 'noopener,noreferrer');
      }
    }
  };

  const isAdmin = Boolean(systemInfo?.is_admin);
  const displayedHistory = perfHistory.slice(-maxVisibleHistoryPoints);
  const restrictionSettings: RestrictionSettings = {
    enableCpuAffinity,
    enableProcessPriority,
    enableEfficiencyMode,
    enableIoPriority,
    enableMemoryPriority,
    autoRestrict,
  };
  const passiveActions = gameOptimizationActions.map((action) => ({
    id: action.id,
    label: action.label,
    onClick: () => {
      void runLoggedCommand(action);
    },
  }));
  const currentTheme = darkMode ? darkTheme : lightTheme;

  return (
    <ThemeProvider theme={currentTheme}>
      <CssBaseline enableColorScheme />
      <Container maxWidth="lg" sx={{ py: 1, height: '100vh', display: 'flex', flexDirection: 'column', overflow: 'hidden' }}>
        <AppHeader
          appVersion={APP_VERSION}
          announcementCount={hasUnseenAnnouncements ? announcements.length : 0}
          hasUpdate={hasUpdate}
          darkMode={darkMode}
          onOpenAnnouncements={openAnnouncements}
          onOpenUpdates={() => {
            void refresh();
            setShowUpdateDialog(true);
          }}
          onOpenBilibiliHome={() => {
            void openExternalLink('https://space.bilibili.com/309820452');
          }}
          onOpenRepository={() => {
            void openExternalLink('https://github.com/shshouse/FuckACE');
          }}
          onToggleTheme={toggleDarkMode}
        />

        <Box display="flex" flexDirection="column" gap={1} sx={{ flex: 1, minHeight: 0, overflow: 'hidden' }}>
          <Box display="flex" gap={1}>
            <PerformancePanel
              history={displayedHistory}
              exportingReport={exportingReport}
              overlayEnabled={overlayEnabled}
              overlayPosition={overlayPosition}
              onExportReport={generateReport}
              onToggleOverlay={handleToggleOverlay}
              onChangeOverlayPosition={handleChangeOverlayPosition}
            />
            <Box display="flex" flexDirection="column" gap={1} sx={{ flex: 1, minWidth: 0, maxWidth: '100%', overflow: 'hidden' }}>
              <SystemInfoCard systemInfo={systemInfo} />
              <MemoryCleanCard
                status={memoryStatus}
                cleaning={cleaning}
                autoMemoryCleanEnabled={autoMemoryCleanOnGameStart}
                autoMemoryCleanThreshold={autoMemoryCleanThreshold}
                onAutoMemoryCleanChange={setAutoMemoryCleanOnGameStart}
                onThresholdChange={setAutoMemoryCleanThreshold}
                onCleanNow={() => {
                  void performCleanup();
                }}
              />
            </Box>
          </Box>

          <Box display="flex" gap={1}>
            <PassiveActionsCard
              loading={loading}
              isAdmin={isAdmin}
              actions={passiveActions}
              onLowerAcePriority={lowerAcePriority}
              onCheckRegistry={checkRegistryPriority}
              onResetRegistry={resetRegistryPriority}
            />
            <RestrictionControlCard
              settings={restrictionSettings}
              isAdmin={isAdmin}
              autoStartEnabled={autoStartEnabled}
              loading={loading}
              isMonitoring={isMonitoring}
              affinityCustomized={affinityCores.length > 0}
              targetCores={affinityCores.length > 0 ? affinityCores : targetCores}
              gameProcesses={gameProcesses}
              processStatus={processStatus}
              onSettingChange={handleSettingChange}
              onToggleAutoStartup={toggleAutoStartup}
              onOpenAffinitySettings={() => setShowAffinityDialog(true)}
              onOpenAceInspection={() => setShowAceInspection(true)}
              onOpenGpuSpoof={() => setShowGpuSpoof(true)}
              onExecute={executeOnce}
            />
          </Box>

          <LogPanel logs={logs} />
        </Box>

        {/* 公告对话框 */}
        <AnnouncementsDialog
          open={showAnnouncements}
          announcements={announcements}
          onClose={() => setShowAnnouncements(false)}
        />

        <UpdateDialog
          open={showUpdateDialog}
          hasUpdate={hasUpdate}
          checking={checkingVersion}
          fetchFailed={fetchError}
          latestVersion={latestVersion}
          onClose={() => setShowUpdateDialog(false)}
          onDownload={() => {
            if (latestVersion) {
              void openExternalLink(latestVersion.download_url);
            }
          }}
        />

        <AffinityCoreDialog
          open={showAffinityDialog}
          logicalCores={systemInfo?.cpu_logical_cores ?? null}
          value={affinityCores}
          onConfirm={setAffinityCores}
          onClose={() => setShowAffinityDialog(false)}
        />

        <RiskSettingDialog
          open={pendingRiskSetting !== null}
          settingLabel={pendingRiskSetting ? riskySettingLabels[pendingRiskSetting] ?? '' : ''}
          onCancel={() => setPendingRiskSetting(null)}
          onConfirm={confirmPendingRiskSetting}
        />

        <AceInspectionDialog
          open={showAceInspection}
          onClose={() => setShowAceInspection(false)}
        />

        <GpuSpoofDialog
          open={showGpuSpoof}
          onClose={() => setShowGpuSpoof(false)}
          isAdmin={isAdmin}
        />

        <FetchErrorSnackbar open={fetchError} />
      </Container>
    </ThemeProvider>
  );
}

export default App;