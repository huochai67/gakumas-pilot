import { invoke } from "@tauri-apps/api/core";

export interface GameSnapshot {
  source: string;
  userId?: string | null;
  userName?: string | null;
  screen?: string | null;
  screenState?: string | null;
  topLayer?: string | null;
  layersActive?: boolean | null;
  loading?: boolean | null;
  errorSheetActive?: boolean | null;
  advActive?: boolean | null;
  maintenance?: string | null;
  masterHash?: string | null;
  frameCount?: number | null;
  tsMs: number;
}

export interface RunStatusDto {
  connected: boolean;
  bridgeAddr: string;
  runningTask?: string | null;
  currentRunId?: string | null;
  pausedHandoff?: string | null;
  masterLoaded: boolean;
  masterHash?: string | null;
  state: GameSnapshot;
}

export interface ScriptEntry {
  relPath: string;
  absPath: string;
  category: string;
}

export interface LuaRunOutput {
  script: string;
  logs: string[];
  result: unknown;
}

export interface BridgeEvent {
  seq: number;
  tsMs: number;
  kind: string;
  payload: unknown;
}

export interface PilotConfig {
  bridge_addr: string;
  control_addr: string;
  scripts_dir: string;
  config_dir?: string;
  data_dir: string;
  runs_dir: string;
  master_pack_path: string;
  safety: {
    block_jewel_spend: boolean;
    block_destructive: boolean;
    handoff_on_unread_story: boolean;
    handoff_on_unknown_modal: boolean;
    max_error_sheet_retries: number;
    loading_stall_secs: number;
  };
  launch: {
    executable?: string | null;
    args: string[];
    working_dir?: string | null;
  };
  schedule: {
    enabled: boolean;
    daily_time: string;
    script: string;
  };
  developer_mode: boolean;
}

export interface ExamSessionSummary {
  active: boolean;
  sessionKey?: string | null;
  mode: string;
  stepCount: number;
  lastTurn: number;
  lastAction: unknown;
  lastSource: string;
  expectedScore?: number | null;
  lastElapsedMs: number;
  totalComputeMs: number;
  lastRollouts: number;
  seedLocked: boolean;
  lastMeta: unknown;
}

export interface ExamSolveResult {
  mode: string;
  source: string;
  action: unknown;
  expectedScore?: number | null;
  elapsedMs: number;
  rollouts: number;
  seedLocked: boolean;
  raw: unknown;
}

export interface RunEntryDto {
  runId: string;
  modifiedMs: number;
  stepsBytes: number;
  stepCount: number;
  hasBundle: boolean;
}

export interface RunStepEntry {
  seq?: number;
  tsMs?: number;
  runId?: string;
  source?: string;
  method?: string;
  params?: unknown;
  ok?: boolean;
  elapsedMs?: number;
  screen?: string;
  topLayer?: string;
  errorCode?: string | null;
  summary?: string;
}

export interface ScreenshotDto {
  width: number;
  height: number;
  bytes: number;
  dataUrl: string;
}

export interface ConfigFieldOption {
  value: string;
  label: string;
}

export interface ConfigFieldSchema {
  key: string;
  label: string;
  type: "boolean" | "integer" | "number" | "string" | "select" | "multiselect" | "string_list" | string;
  description?: string | null;
  section?: string | null;
  default: unknown;
  min?: number | null;
  max?: number | null;
  step?: number | null;
  placeholder?: string | null;
  options: ConfigFieldOption[];
}

export interface ScriptUiDescriptor {
  title: string;
  subtitle?: string | null;
  icon?: string | null;
  placement?: string | null;
  pollMs?: number | null;
  liveReaders?: string[];
  order?: number | null;
}

export interface ScriptManifest {
  id: string;
  name: string;
  description?: string | null;
  relPath: string;
  category: string;
  configNamespace: string;
  configSchema: ConfigFieldSchema[];
  configDefaults: Record<string, unknown>;
  ui?: ScriptUiDescriptor | null;
}

export interface SduiPillItem {
  text: string;
  sub?: string;
  tone?: string;
  highlight?: boolean;
  muted?: boolean;
  action?: string;
  payload?: Record<string, unknown>;
  openLua?: string;
}

export interface SduiTileItem {
  title: string;
  subtitle?: string;
  tag?: string;
  tone?: string;
  badges?: { text: string; tone?: string }[];
  muted?: boolean;
  strikethrough?: boolean;
  highlight?: boolean;
  action?: string;
  payload?: Record<string, unknown>;
}

export interface SduiStaminaChartStep {
  stepNumber?: number;
  stepType?: string;
  kind?: string;
  shortLabel?: string;
  startStamina?: number;
  endStamina?: number;
  imm?: number;
}

export interface SduiStaminaChartCandidate {
  stepType: string;
  kind?: string;
  label?: string;
  q?: number;
  imm?: number;
  pen?: number;
  nextStamina?: number;
  deltaStamina?: number;
  chosen?: boolean;
}

export interface SduiNode {
  type: string;
  title?: string;
  subtitle?: string;
  text?: string;
  label?: string;
  value?: unknown;
  sub?: string;
  tone?: "neutral" | "emerald" | "rose" | "amber" | "sky" | "indigo" | "violet" | string;
  columns?: number;
  gap?: number;
  action?: string;
  payload?: Record<string, unknown>;
  needsGame?: boolean;
  exclusive?: boolean;
  disabled?: boolean;
  placeholder?: string;
  checked?: boolean;
  options?: ConfigFieldOption[];
  badges?: { text: string; tone?: string }[];
  rows?: SduiNode[];
  items?: SduiNode[];
  pills?: SduiPillItem[];
  tiles?: SduiTileItem[];
  columnsSpec?: { key: string; label: string }[];
  children?: SduiNode[];
  badge?: string;
  actionLabel?: string;
  min?: number;
  max?: number;
  step?: number;
  unit?: string;
  leftSpan?: number;
  rightSpan?: number;
  left?: SduiNode;
  right?: SduiNode;
  emptyText?: string;
  rightText?: string;
  openLua?: string;
  maxStamina?: number;
  currentStamina?: number;
  targetStamina?: number;
  dangerStamina?: number;
  endsWithExam?: boolean;
  remainRefreshCount?: number | null;
  plannedRefreshes?: number;
  dpValue?: number;
  steps?: SduiStaminaChartStep[];
  candidates?: SduiStaminaChartCandidate[];
}

export interface UiActionOutput {
  script: string;
  action: string;
  logs: string[];
  result: unknown;
  message?: string | null;
  tone?: string | null;
  openLua?: string | null;
  uiTree?: SduiNode | null;
}

export const api = {
  getStatus: () => invoke<RunStatusDto>("get_status"),
  connectBridge: () => invoke<unknown>("connect_bridge"),
  disconnectBridge: () => invoke<void>("disconnect_bridge"),
  refreshState: () => invoke<GameSnapshot>("refresh_state"),
  listScripts: () => invoke<ScriptEntry[]>("list_scripts"),
  listScriptManifests: () => invoke<ScriptManifest[]>("list_script_manifests"),
  getScriptConfig: (namespace: string, defaults?: Record<string, unknown>) =>
    invoke<Record<string, unknown>>("get_script_config", { namespace, defaults }),
  saveScriptConfig: (namespace: string, value: Record<string, unknown>) =>
    invoke<void>("save_script_config", { namespace, value }),
  resetScriptConfig: (namespace: string, defaults?: Record<string, unknown>) =>
    invoke<Record<string, unknown>>("reset_script_config", { namespace, defaults }),
  renderScriptUi: (relPath: string) => invoke<SduiNode>("render_script_ui", { relPath }),
  invokeScriptUiAction: (
    relPath: string,
    action: string,
    payload?: Record<string, unknown>,
    exclusive?: boolean,
    confirmDanger?: boolean,
  ) =>
    invoke<UiActionOutput>("invoke_script_ui_action", {
      relPath,
      action,
      payload,
      exclusive,
      confirmDanger,
    }),
  readScript: (relPath: string) => invoke<string>("read_script", { relPath }),
  saveScript: (relPath: string, content: string) =>
    invoke<void>("save_script", { relPath, content }),
  runScript: (script: string, args?: unknown, confirmDanger?: boolean) =>
    invoke<LuaRunOutput>("run_script", { script, args, confirmDanger }),
  evalLua: (code: string, confirmDanger?: boolean) =>
    invoke<LuaRunOutput>("eval_lua", { code, confirmDanger }),
  stopTask: () => invoke<void>("stop_task"),
  resumeHandoff: () => invoke<void>("resume_handoff"),
  callBridge: (method: string, params?: unknown, confirmDanger?: boolean) =>
    invoke<unknown>("call_bridge", { method, params, confirmDanger }),
  syncMasterPack: (force?: boolean) => invoke<unknown>("sync_master_pack", { force }),
  exportBundle: (runId?: string) => invoke<string>("export_bundle", { runId }),
  launchGame: () => invoke<string>("launch_game"),
  getConfig: () => invoke<PilotConfig>("get_config"),
  saveConfig: (cfg: PilotConfig) => invoke<void>("save_config", { cfg }),
  getExamSession: () => invoke<ExamSessionSummary>("get_exam_session"),
  solveLiveExam: (mode?: string, budgetMs?: number) =>
    invoke<ExamSolveResult>("solve_live_exam", { mode, budgetMs }),
  listRuns: (limit?: number) => invoke<RunEntryDto[]>("list_runs", { limit }),
  readRunSteps: (runId: string, tail?: number) =>
    invoke<RunStepEntry[]>("read_run_steps", { runId, tail }),
  captureScreenshot: () => invoke<ScreenshotDto>("capture_screenshot"),
};
