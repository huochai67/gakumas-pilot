import { invoke } from "@tauri-apps/api/core";
import type {
  ContestApplyFormationRequest,
  ContestApplyFormationResult,
  ContestOptimizeOptions,
  ContestOptimizeResult,
  ContestResult,
  ContestState,
} from "./contest";

export interface GameSnapshot {
  source: string;
  userId?: string | null;
  userName?: string | null;
  screen?: string | null;
  screenState?: string | null;
  topLayer?: string | null;
  layersActive?: boolean | null;
  sheetReady?: boolean | null;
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
  taskProgress?: unknown;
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

export interface ScriptManifest {
  id: string;
  name: string;
  description?: string | null;
  relPath: string;
  category: string;
  configNamespace: string;
  configSchema: ConfigFieldSchema[];
  configDefaults: Record<string, unknown>;
}

export interface TaskViewProps {
  manifest: ScriptManifest;
  connected: boolean;
  busy: boolean;
  runTask: (args: Record<string, unknown>) => Promise<LuaRunOutput>;
  onOpenConfig: (relPath: string) => void;
  onOpenLua?: (relPath: string) => void;
  notify: (msg: string, level?: "info" | "success" | "error") => void;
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
  readLive: (method: string) => invoke<unknown>("read_live", { method }),
  evalOffline: (code: string, snapshot: unknown) =>
    invoke<LuaRunOutput>("eval_offline", { code, snapshot }),
  readScript: (relPath: string) => invoke<string>("read_script", { relPath }),
  saveScript: (relPath: string, content: string, createNew: boolean) =>
    invoke<void>("save_script", { relPath, content, createNew }),
  runScript: (script: string, args?: unknown, confirmDanger?: boolean, confirmTowerRetire?: boolean) =>
    invoke<LuaRunOutput>("run_script", { script, args, confirmDanger, confirmTowerRetire }),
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
  contestState: () => invoke<ContestState>("contest_state"),
  contest: (requestId: string, revision: string, samples: number) =>
    invoke<ContestResult>("contest", { requestId, revision, samples }),
  contestOptimize: (requestId: string, revision: string, options: ContestOptimizeOptions) =>
    invoke<ContestOptimizeResult>("contest_optimize", { requestId, revision, options }),
  contestApplyFormation: (request: ContestApplyFormationRequest) =>
    invoke<ContestApplyFormationResult>("contest_apply_formation", { request }),
  cancelContest: (requestId: string) => invoke<boolean>("cancel_contest", { requestId }),
  listRuns: (limit?: number) => invoke<RunEntryDto[]>("list_runs", { limit }),
  readRunSteps: (runId: string, tail?: number) =>
    invoke<RunStepEntry[]>("read_run_steps", { runId, tail }),
  captureScreenshot: () => invoke<ScreenshotDto>("capture_screenshot"),
};
