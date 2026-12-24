export interface ProcessStatus {
  target_cores: number[];
  sguard64_found: boolean;
  sguard64_restricted: boolean;
  sguardsvc64_found: boolean;
  sguardsvc64_restricted: boolean;
  ace_tray_found: boolean;
  ace_tray_restricted: boolean;
  ace_service_found: boolean;
  ace_service_restricted: boolean;
  message: string;
}

export interface LogEntry {
  id: number;
  timestamp: string;
  message: string;
}

export interface SystemInfo {
  cpu_model: string;
  cpu_cores: number;
  cpu_logical_cores: number;
  os_name: string;
  os_version: string;
  is_admin: boolean;
  total_memory_gb: number;
  webview2_env: string;
}
export interface ProcessPerformance {
  pid:number;
  name:string;
  cpu_usage:number;
  memory_mb:number;
  disk_total_read_bytes: number;
  disk_total_write_bytes: number;
}
export interface PerfDataPoint{
  time: string;
  sguard_cpu: number | null;
  sguard_mem: number | null;
  sguardsvc_cpu: number | null;
  sguardsvc_mem: number | null;
  sguard_io:number | null;
  sguardsvc_io: number | null;
  acetray_cpu: number | null;
  acetray_mem: number | null;
  acetray_io: number | null;
  aceservice_cpu: number | null;
  aceservice_mem: number | null;
  aceservice_io: number | null;
}
export interface RestrictionSettings {
  enableCpuAffinity:boolean;
  enableProcessPriority:boolean;
  enableEfficiencyMode:boolean;
  enableIoPriority:boolean;
  enableMemoryPriority:boolean;
  autoRestrict:boolean;
}

export type RestrictionSettingKey = keyof RestrictionSettings;

export interface MemoryCleanStatus {
  memory_percent: number;
  used_memory_gb: number;
  total_memory_gb: number;
}

export interface MemoryCleanResult {
  memory_freed_mb: number;
  processes_trimmed: number;
  processes_total: number;
  messages: string[];
}


export interface AceReportItem {
  level: 'ok' | 'warn' | 'info' | string;
  title: string;
  detail: string;
}

export interface AceInstallation {
  path: string;
  kind: string;
  size_mb: number;
  files: number;
  active: boolean;
}

export interface AceReport {
  installed: boolean;
  processes: string[];
  services: string[];
  drivers: string[];
  installations: AceInstallation[];
  items: AceReportItem[];
}

export interface GpuAdapter {
  registry_path: string;
  instance_id: string;
  name: string;
  raw_device_desc: string;
  spoofed: boolean;
  original_name: string | null;
}

export interface ShaderCacheItem {
  label: string;
  path: string;
  bytes: number;
}

export interface ShaderCacheInfo {
  total_bytes: number;
  items: ShaderCacheItem[];
}

export interface ShaderCleanResult {
  freed_bytes: number;
  removed_count: number;
  skipped_count: number;
}

export type OverlayPosition = 'top-left' | 'top-right';

export interface OverlayConfig {
  enabled: boolean;
  position: OverlayPosition;
}
