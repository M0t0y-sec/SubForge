export type ThemeMode = 'dark' | 'light' | 'system';
export type ViewId = 'home' | 'tasks' | 'editor' | 'models' | 'glossary' | 'settings';
export type RuntimeMode = 'tauri' | 'http' | 'demo';

export type JobStatus = 'queued' | 'running' | 'paused' | 'completed' | 'failed' | 'cancelled';
export type StageKey = 'extract' | 'asr' | 'translate' | 'layout_qa' | 'export';
export type TranslationMode = 'fast' | 'standard' | 'polish';
export type SubtitleFormat = 'srt' | 'ass' | 'vtt' | 'lrc' | 'txt' | 'mkv_soft' | 'mp4_hard';
export type EditorViewMode = 'bilingual' | 'target' | 'source';

export interface HardwareProfile {
  gpuName: string;
  vramTotalGb: number;
  vramUsedGb: number;
  gpuUtilizationPct: number;
  cudaVersion: string | null;
  backend: 'cuda' | 'vulkan' | 'metal' | 'cpu';
  cpuModel: string;
  cpuCores: number;
  ramTotalGb: number;
  recommendedAsrModel: string;
  recommendedCjkAsrModel: string;
  recommendedCloudTranslator: string;
  recommendedLocalTranslator: string;
  estimatedMinutesPerHourVideo: number;
  estimatedSpeedMultiplier: number;
  summary: string;
}

export interface StageProgress {
  key: StageKey;
  label: string;
  progress: number; // 0..100
  status: 'pending' | 'running' | 'done' | 'failed';
  detail: string;
}

export interface RecoveryLogEntry {
  id: string;
  timestamp: string;
  kind: 'vad' | 'hallucination' | 'rate_limit' | 'failover' | 'oom';
  message: string;
}

export interface ProjectSummary {
  id: string;
  name: string;
  mediaPath: string;
  mediaUrl?: string | null;
  durationSec: number;
  sourceLang: string;
  targetLang: string;
  bilingual: boolean;
  asrEngine: string;
  translatorEngine: string;
  translationMode: TranslationMode;
  outputFormat: SubtitleFormat;
  status: JobStatus;
  progress: number; // 0..100
  stages: [number, number, number, number, number]; // extract, asr, translate, layout_qa, export
  speedMultiplier: number;
  etaSec: number | null;
  costRmb: number;
  estimatedCostRmb: number;
  cacheHitPct: number;
  segmentCount: number;
  completedSegments: number;
  thumbnailGradient: string;
  thumbnailUrl?: string | null;
  error?: string | null;
  updatedAtLabel: string;
  createdAt: string;
}

export interface CreateJobRequest {
  mediaPaths: string[];
  url?: string | null;
  sourceLang: string;
  targetLang: string;
  bilingual: boolean;
  asrEngine: string;
  asrModel?: string | null;
  translatorEngine: string;
  translatorProvider?: string | null;
  translatorModel?: string | null;
  translationMode: TranslationMode;
  outputFormat: SubtitleFormat;
  stylePreset?: string;
}

export interface CreateJobResponse {
  jobIds: string[];
  projects: ProjectSummary[];
}

export interface DeleteJobResponse {
  deleted: boolean;
}

export interface ClearJobsResponse {
  deletedCount: number;
}

export interface JobTelemetry {
  gpuUtilizationPct: number;
  vramUsedGb: number;
  vramTotalGb: number;
  apiConcurrency: number;
  apiMaxConcurrency: number;
  costRmb: number;
  estimatedCostRmb: number;
  cacheHitPct: number;
}

export interface LivePreviewItem {
  id: string;
  index: number;
  startSec: number;
  endSec: number;
  sourceText: string;
  targetText: string;
}

export interface JobDetail {
  project: ProjectSummary;
  stages: StageProgress[];
  telemetry: JobTelemetry;
  livePreview: LivePreviewItem[];
  recoveryLogs: RecoveryLogEntry[];
  summaryLine: string;
  error?: string | null;
}

export type QaIssueCode = 'low_confidence' | 'cps_high' | 'overlap' | 'line_too_long' | 'untranslated';

export interface QaFlag {
  code: QaIssueCode;
  label: string;
  severity: 'warning' | 'error';
}

export interface SubtitleSegment {
  id: string;
  projectId: string;
  index: number;
  startSec: number;
  endSec: number;
  sourceText: string;
  targetText: string;
  speaker?: string | null;
  confidence: number; // 0..1
  cps: number;
  qaFlags: QaFlag[];
}

export interface ListSegmentsResponse {
  projectId: string;
  durationSec: number;
  waveformPeaks: number[]; // normalized 0..1 array
  segments: SubtitleSegment[];
}

export interface UpdateSegmentRequest {
  projectId: string;
  segmentId: string;
  startSec?: number;
  endSec?: number;
  sourceText?: string;
  targetText?: string;
}

export interface RetranslateSegmentRequest {
  projectId: string;
  segmentId: string;
  mode?: TranslationMode;
  providerId?: string;
}

export interface SplitSegmentRequest {
  projectId: string;
  segmentId: string;
  splitAtSec?: number;
}

export interface MergeSegmentsRequest {
  projectId: string;
  segmentIds: [string, string];
}

export interface ExportSubtitlesRequest {
  projectId: string;
  format: SubtitleFormat;
  bilingual: boolean;
  outputPath?: string | null;
}

export interface ExportSubtitlesResponse {
  outputPath: string;
  format: SubtitleFormat;
  segmentCount: number;
  message: string;
}

export type ModelCategory = 'asr' | 'translation' | 'vad';
export type ModelStatus = 'active' | 'installed' | 'downloading' | 'available';

export interface LocalModel {
  id: string;
  name: string;
  category: ModelCategory;
  categoryLabel: string;
  description: string;
  sizeLabel: string;
  speedLabel: string;
  languagesLabel: string;
  tags: Array<{ label: string; tone: 'ok' | 'ac' | 'mu' | 'wa' }>;
  status: ModelStatus;
  downloadProgress: number; // 0..100
  mirror?: 'huggingface' | 'hf-mirror' | 'modelscope';
  localPath?: string | null;
  engine?: string;
  source?: 'catalog' | 'local_scan' | 'ollama';
}

export interface WhisperCliCheck {
  path: string;
  exists: boolean;
  isConsoleCli: boolean;
  valid: boolean;
  message: string;
}

export interface PickPathResponse {
  path: string | null;
}

export type ProviderStatus = 'healthy' | 'rate_limited' | 'unconfigured' | 'error';

export interface CloudProvider {
  id: string;
  name: string;
  model: string;
  kind: 'translation' | 'asr';
  brandColor: string;
  status: ProviderStatus;
  statusLabel: string;
  latencyMs: number | null;
  monthlySpendRmb: number;
  failoverPriority: number | null; // 1, 2, 3... or null if disabled/unranked
  enabled: boolean;
  hasApiKey: boolean;
  baseUrl?: string | null;
}

export interface SaveProviderRequest {
  id: string;
  apiKey?: string | null;
  model?: string;
  baseUrl?: string | null;
  enabled?: boolean;
}

export interface TestProviderResponse {
  id: string;
  ok: boolean;
  latencyMs: number | null;
  status: ProviderStatus;
  message: string;
}

export interface GlossaryTerm {
  id: string;
  source: string;
  target: string;
  scope: 'global' | string; // 'global' or project name/id
  scopeLabel: string;
  origin: 'manual' | 'ai';
  doNotTranslate?: boolean;
}

export interface GlossarySuggestion {
  id: string;
  projectId: string;
  projectName: string;
  source: string;
  target: string;
  context?: string;
}

export interface ListGlossaryResponse {
  terms: GlossaryTerm[];
  suggestions: GlossarySuggestion[];
}

export interface UpsertGlossaryTermRequest {
  id?: string;
  source: string;
  target: string;
  scope: string;
  origin?: 'manual' | 'ai';
  doNotTranslate?: boolean;
}

export interface AppSettings {
  uiLanguage: 'zh-CN' | 'zh-TW' | 'en-US' | 'ja-JP';
  theme: ThemeMode;
  defaultOutputDir: string;
  subtitleNamingTemplate: string;
  streamingPipeline: boolean;
  autoHallucinationFix: boolean;
  autoVramFallback: boolean;
  perJobCostLimitRmb: number;
  mpvPluginEnabled: boolean;
  mpvServerEndpoint: string;
  potPlayerPluginInstalled: boolean;
  watchFolderEnabled: boolean;
  watchFolderPath: string;
  localFirstMode: boolean;
  sendAnonymousCrashReports: boolean;
  preferredMirror: 'huggingface' | 'hf-mirror' | 'modelscope';
  onboardingCompleted: boolean;
  userMode: 'local_first' | 'cloud_boost';
  extraModelDirs: string[];
  whisperCliPath: string;
  ollamaBaseUrl: string;
}

export interface PickMediaFilesResponse {
  paths: string[];
}

export interface ExportDiagnosticsResponse {
  archivePath: string;
  sizeKb: number;
  message: string;
}

export type EngineEvent =
  | {
      type: 'job_progress';
      jobId: string;
      progress: number;
      stages: [number, number, number, number, number];
      speedMultiplier: number;
      etaSec: number | null;
      completedSegments: number;
      segmentCount: number;
      costRmb: number;
    }
  | {
      type: 'job_status';
      jobId: string;
      status: JobStatus;
      message?: string | null;
      error?: string | null;
    }
  | {
      type: 'segment_preview';
      jobId: string;
      segment: LivePreviewItem;
    }
  | {
      type: 'telemetry';
      gpuUtilizationPct: number;
      vramUsedGb: number;
      vramTotalGb: number;
      apiConcurrency: number;
      apiMaxConcurrency: number;
    }
  | {
      type: 'recovery_log';
      jobId: string;
      entry: RecoveryLogEntry;
    }
  | {
      type: 'model_download';
      modelId: string;
      progress: number;
      status: ModelStatus;
    };
