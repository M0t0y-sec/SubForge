import { create } from 'zustand';
import type {
  AppSettings,
  CloudProvider,
  EngineEvent,
  GlossarySuggestion,
  GlossaryTerm,
  HardwareProfile,
  JobDetail,
  LivePreviewItem,
  LocalModel,
  ProjectSummary,
  RuntimeMode,
  SubtitleFormat,
  SubtitleSegment,
  ThemeMode,
  TranslationMode,
  ViewId,
  WhisperCliCheck,
} from '../types/subforge';
import { bridge } from '../lib/bridge';
import { DEFAULT_SETTINGS, DEMO_HARDWARE } from '../lib/demoData';

export interface PresetConfig {
  sourceLang: string;
  targetLang: string;
  asrEngine: string;
  asrModel?: string | null;
  translatorEngine: string;
  translatorProvider?: string | null;
  translatorModel?: string | null;
  translationMode: TranslationMode;
  outputFormat: SubtitleFormat;
  bilingual: boolean;
}

export interface NotificationItem {
  id: string;
  title: string;
  body: string;
  time: string;
  read: boolean;
  tone: 'ok' | 'wa' | 'ac';
}

export interface ToastMessage {
  id: number;
  text: string;
  tone: 'ok' | 'wa' | 'er' | 'ac';
  actionLabel?: string;
  onAction?: () => void;
}

interface AppState {
  // Navigation & shell
  activeView: ViewId;
  runtimeMode: RuntimeMode;
  resolvedTheme: 'dark' | 'light';
  commandPaletteOpen: boolean;
  onboardingOpen: boolean;
  dropFlashToken: number;

  // Core data
  hardware: HardwareProfile;
  gpuHistory: number[];
  projects: ProjectSummary[];
  selectedJobId: string | null;
  jobDetail: JobDetail | null;
  livePreviewByJob: Record<string, LivePreviewItem[]>;

  // Editor state
  activeEditorProjectId: string;
  editorDurationSec: number;
  editorWaveformPeaks: number[];
  editorSegments: SubtitleSegment[];
  editorUndoStack: SubtitleSegment[][];
  editorRedoStack: SubtitleSegment[][];
  editorSaveState: 'saved' | 'saving';

  // Models, providers, glossary, settings
  models: LocalModel[];
  whisperCliCheck: WhisperCliCheck | null;
  whisperCliInstalling: boolean;
  whisperCliInstallProgress: number;
  providers: CloudProvider[];
  glossaryTerms: GlossaryTerm[];
  glossarySuggestions: GlossarySuggestion[];
  settings: AppSettings;

  // Home presets
  preset: PresetConfig;

  // Notifications & toast
  notifications: NotificationItem[];
  toast: ToastMessage | null;

  // Lifecycle & actions
  bootstrap: () => Promise<() => void>;
  setActiveView: (view: ViewId) => void;
  setTheme: (mode: ThemeMode) => void;
  toggleTheme: () => void;
  setCommandPaletteOpen: (open: boolean) => void;
  setOnboardingOpen: (open: boolean) => void;
  triggerNewTaskFocus: () => void;
  updatePreset: (patch: Partial<PresetConfig>) => void;

  // Job actions
  selectJob: (jobId: string) => Promise<void>;
  createJobFromPaths: (paths: string[], url?: string | null) => Promise<void>;
  pauseJob: (jobId: string) => Promise<void>;
  resumeJob: (jobId: string) => Promise<void>;
  cancelJob: (jobId: string) => Promise<void>;
  deleteJob: (jobId: string) => Promise<void>;
  clearFinishedJobs: () => Promise<void>;
  retryJob: (project: ProjectSummary) => Promise<void>;
  pauseAllRunning: () => Promise<void>;

  // Editor actions
  openProjectInEditor: (projectId: string) => Promise<void>;
  updateSegmentLocal: (segmentId: string, patch: Partial<SubtitleSegment>) => Promise<void>;
  retranslateSegment: (segmentId: string, mode?: TranslationMode) => Promise<void>;
  splitSegment: (segmentId: string, splitAtSec?: number) => Promise<void>;
  mergeWithNextSegment: (segmentId: string) => Promise<void>;
  bulkReplaceInSegments: (find: string, replace: string, useRegex: boolean, targetField: 'target' | 'source' | 'both') => Promise<number>;
  undoEditor: () => void;
  redoEditor: () => void;
  exportCurrentSubtitles: (format: SubtitleFormat, bilingual: boolean) => Promise<void>;

  // Models & providers
  rescanModels: () => Promise<void>;
  validateWhisperCli: (path: string) => Promise<WhisperCliCheck>;
  installWhisperCli: (backend?: string) => Promise<WhisperCliCheck>;
  addExtraModelDir: (dir: string) => Promise<void>;
  removeExtraModelDir: (dir: string) => Promise<void>;
  downloadModel: (modelId: string, mirror?: 'huggingface' | 'hf-mirror' | 'modelscope') => Promise<void>;
  deleteModel: (modelId: string) => Promise<void>;
  setDefaultModel: (modelId: string) => Promise<void>;
  applyHardwareRecommendation: () => Promise<void>;
  saveProvider: (id: string, patch: { apiKey?: string; model?: string; baseUrl?: string; enabled?: boolean }) => Promise<void>;
  testProvider: (id: string) => Promise<void>;
  moveFailoverPriority: (id: string, direction: 'up' | 'down') => Promise<void>;

  // Glossary
  upsertGlossaryTerm: (source: string, target: string, scope: string, origin?: 'manual' | 'ai', doNotTranslate?: boolean) => Promise<void>;
  deleteGlossaryTerm: (id: string) => Promise<void>;
  acceptGlossarySuggestion: (suggestionId: string) => Promise<void>;
  dismissGlossarySuggestion: (suggestionId: string) => void;
  importGlossaryCsv: (csv: string) => Promise<number>;

  // Settings & notifications
  updateSettings: (patch: Partial<AppSettings>) => Promise<void>;
  markAllNotificationsRead: () => void;
  showToast: (text: string, tone?: ToastMessage['tone'], actionLabel?: string, onAction?: () => void) => void;
  dismissToast: () => void;
}

function resolveTheme(mode: ThemeMode): 'dark' | 'light' {
  if (mode === 'dark' || mode === 'light') return mode;
  if (typeof window !== 'undefined' && window.matchMedia?.('(prefers-color-scheme: light)').matches) {
    return 'light';
  }
  return 'dark';
}

let toastTimer: number | null = null;
let toastSeq = 0;

interface InitialBootstrapPayload {
  mode: RuntimeMode;
  hardware: HardwareProfile;
  projects: ProjectSummary[];
  models: LocalModel[];
  providers: CloudProvider[];
  glossary: { terms: GlossaryTerm[]; suggestions: GlossarySuggestion[] };
  settings: AppSettings;
  firstJobId: string | null;
  jobDetail: JobDetail | null;
  segResp: Awaited<ReturnType<typeof bridge.listSegments>> | null;
}

// Single-flight guard so detectHardware() & startup IPCs execute strictly once even in React StrictMode
let initialBootstrapPromise: Promise<InitialBootstrapPayload> | null = null;

function loadInitialBootstrapOnce(): Promise<InitialBootstrapPayload> {
  if (!initialBootstrapPromise) {
    initialBootstrapPromise = (async () => {
      const mode = await bridge.detectRuntime();
      const [hardware, projects, models, providers, glossary, settings] = await Promise.all([
        bridge.detectHardware(),
        bridge.listProjects(),
        bridge.listModels(),
        bridge.listProviders(),
        bridge.listGlossary(),
        bridge.getSettings(),
      ]);
      const firstJobId = projects[0]?.id ?? null;
      const [jobDetail, segResp] = await Promise.all([
        firstJobId ? bridge.getJobDetail(firstJobId) : Promise.resolve(null),
        firstJobId ? bridge.listSegments(firstJobId) : Promise.resolve(null),
      ]);
      return {
        mode,
        hardware,
        projects,
        models,
        providers,
        glossary,
        settings,
        firstJobId,
        jobDetail,
        segResp,
      };
    })();
  }
  return initialBootstrapPromise;
}

export const useAppStore = create<AppState>((set, get) => ({
  activeView: 'home',
  runtimeMode: 'demo',
  resolvedTheme: 'dark',
  commandPaletteOpen: false,
  onboardingOpen: false,
  dropFlashToken: 0,

  hardware: DEMO_HARDWARE,
  gpuHistory: [46, 52, 60, 58, 65, 72, 69, 76, 80, 75, 82, 78, 74, 83, 86, 79, 72, 81, 84, 77, 75, 78],
  projects: [],
  selectedJobId: null,
  jobDetail: null,
  livePreviewByJob: {},

  activeEditorProjectId: 'proj-lightning',
  editorDurationSec: 45.4,
  editorWaveformPeaks: [],
  editorSegments: [],
  editorUndoStack: [],
  editorRedoStack: [],
  editorSaveState: 'saved',

  models: [],
  whisperCliCheck: null,
  whisperCliInstalling: false,
  whisperCliInstallProgress: 0,
  providers: [],
  glossaryTerms: [],
  glossarySuggestions: [],
  settings: DEFAULT_SETTINGS,

  preset: {
    sourceLang: 'auto',
    targetLang: 'zh-CN',
    asrEngine: 'Whisper large-v3-turbo',
    asrModel: 'whisper-large-v3-turbo',
    translatorEngine: 'DeepSeek V3',
    translatorProvider: 'deepseek',
    translatorModel: 'deepseek-chat',
    translationMode: 'standard',
    outputFormat: 'srt',
    bilingual: true,
  },

  notifications: [
    {
      id: 'n-1',
      title: 'Lecture_Quantum_07 已完成',
      body: '已保存在视频旁边，用任意播放器打开即可。用时 3 分 48 秒 · ¥0.36',
      time: '2 小时前',
      read: false,
      tone: 'ok',
    },
    {
      id: 'n-2',
      title: '自动限流恢复',
      body: 'DeepSeek 遇 429 限流，AIMD 已自动降低并发并平滑恢复，无需操作。',
      time: '8 分钟前',
      read: false,
      tone: 'wa',
    },
    {
      id: 'n-3',
      title: 'AI 发现 3 个新术语',
      body: '在 Lightning_Documentary_4K 中提取到 sprite、leader stroke、Van de Graaff。',
      time: '5 分钟前',
      read: true,
      tone: 'ac',
    },
  ],
  toast: null,

  bootstrap: async () => {
    const {
      mode,
      hardware,
      projects,
      models,
      providers,
      glossary,
      settings,
      firstJobId,
      jobDetail,
      segResp,
    } = await loadInitialBootstrapOnce();

    const resolvedTheme = resolveTheme(settings.theme);
    document.documentElement.dataset.theme = resolvedTheme;

    const initialGpuHistory =
      mode === 'demo'
        ? get().gpuHistory
        : Array.from({ length: 22 }, () => Math.max(8, Math.min(100, hardware.gpuUtilizationPct || 8)));

    set({
      runtimeMode: mode,
      hardware,
      gpuHistory: initialGpuHistory,
      projects,
      selectedJobId: firstJobId,
      jobDetail,
      livePreviewByJob: jobDetail ? { [jobDetail.project.id]: jobDetail.livePreview } : {},
      activeEditorProjectId: firstJobId ?? 'proj-lightning',
      editorDurationSec: segResp?.durationSec ?? 45.4,
      editorWaveformPeaks: segResp?.waveformPeaks ?? [],
      editorSegments: segResp?.segments ?? [],
      models,
      providers,
      glossaryTerms: glossary.terms,
      glossarySuggestions: glossary.suggestions,
      settings,
      resolvedTheme,
      onboardingOpen: !settings.onboardingCompleted,
    });

    // Subscribe to engine events with rAF coalescing for smooth telemetry
    let pendingTelemetry: Extract<EngineEvent, { type: 'telemetry' }> | null = null;
    let rafId: number | null = null;

    const flushTelemetry = () => {
      rafId = null;
      if (!pendingTelemetry) return;
      const ev = pendingTelemetry;
      pendingTelemetry = null;
      set((state) => {
        const nextHistory = [...state.gpuHistory.slice(1), ev.gpuUtilizationPct];
        const nextDetail = state.jobDetail
          ? {
              ...state.jobDetail,
              telemetry: {
                ...state.jobDetail.telemetry,
                gpuUtilizationPct: ev.gpuUtilizationPct,
                vramUsedGb: ev.vramUsedGb,
                vramTotalGb: ev.vramTotalGb,
                apiConcurrency: ev.apiConcurrency,
                apiMaxConcurrency: ev.apiMaxConcurrency,
              },
            }
          : null;
        return {
          gpuHistory: nextHistory,
          hardware: {
            ...state.hardware,
            gpuUtilizationPct: ev.gpuUtilizationPct,
            vramUsedGb: ev.vramUsedGb,
          },
          jobDetail: nextDetail,
        };
      });
    };

    const unsub = await bridge.subscribeEvents((event) => {
      if (event.type === 'telemetry') {
        pendingTelemetry = event;
        if (rafId === null) {
          rafId = window.requestAnimationFrame(flushTelemetry);
        }
        return;
      }

      if (event.type === 'job_progress') {
        set((state) => {
          const projects = state.projects.map((p) =>
            p.id === event.jobId
              ? {
                  ...p,
                  progress: event.progress,
                  stages: event.stages,
                  speedMultiplier: event.speedMultiplier,
                  etaSec: event.etaSec,
                  completedSegments: event.completedSegments,
                  segmentCount: event.segmentCount,
                  costRmb: event.costRmb,
                  updatedAtLabel: p.status === 'running' ? `处理中 ${event.progress}%` : p.updatedAtLabel,
                }
              : p,
          );
          let jobDetail = state.jobDetail;
          if (jobDetail && jobDetail.project.id === event.jobId) {
            const updatedProj = projects.find((p) => p.id === event.jobId) ?? jobDetail.project;
            const stages = jobDetail.stages.map((st, idx) => {
              const p = event.stages[idx] ?? st.progress;
              return {
                ...st,
                progress: p,
                status: p >= 100 ? ('done' as const) : p > 0 ? ('running' as const) : ('pending' as const),
              };
            });
            jobDetail = {
              ...jobDetail,
              project: updatedProj,
              stages,
              telemetry: {
                ...jobDetail.telemetry,
                costRmb: event.costRmb,
              },
            };
          }
          return { projects, jobDetail };
        });
        return;
      }

      if (event.type === 'segment_preview') {
        set((state) => {
          const current = state.livePreviewByJob[event.jobId] ?? [];
          const deduped = current.filter((item) => item.id !== event.segment.id);
          const next = [event.segment, ...deduped].slice(0, 8);
          return {
            livePreviewByJob: {
              ...state.livePreviewByJob,
              [event.jobId]: next,
            },
          };
        });
        return;
      }

      if (event.type === 'job_status') {
        const errText = event.error ?? event.message ?? null;
        const labelForStatus = (st: typeof event.status, prev: string) => {
          if (st === 'failed') return '处理失败';
          if (st === 'completed') return '已完成';
          if (st === 'paused') return '已暂停';
          if (st === 'cancelled') return '已取消';
          if (st === 'queued') return '排队中';
          return prev;
        };

        set((state) => {
          const projects = state.projects.map((p) =>
            p.id === event.jobId
              ? {
                  ...p,
                  status: event.status,
                  error: event.status === 'failed' ? errText ?? p.error ?? '任务执行失败' : null,
                  etaSec:
                    event.status === 'failed' || event.status === 'cancelled' || event.status === 'completed'
                      ? null
                      : p.etaSec,
                  speedMultiplier: event.status === 'failed' || event.status === 'cancelled' ? 0 : p.speedMultiplier,
                  updatedAtLabel: labelForStatus(event.status, p.updatedAtLabel),
                }
              : p,
          );

          let jobDetail = state.jobDetail;
          if (jobDetail && jobDetail.project.id === event.jobId) {
            const updatedProj = projects.find((p) => p.id === event.jobId) ?? jobDetail.project;
            const stages =
              event.status === 'failed'
                ? jobDetail.stages.map((st, idx) => {
                    const firstIncomplete = jobDetail!.stages.findIndex((x) => x.progress < 100);
                    if (idx === (firstIncomplete >= 0 ? firstIncomplete : 0)) {
                      return { ...st, status: 'failed' as const, detail: '执行失败' };
                    }
                    return st;
                  })
                : event.status === 'completed'
                  ? jobDetail.stages.map((st) => ({ ...st, progress: 100, status: 'done' as const }))
                  : jobDetail.stages;

            jobDetail = {
              ...jobDetail,
              project: updatedProj,
              stages,
              error: event.status === 'failed' ? updatedProj.error : null,
            };
          }

          return { projects, jobDetail };
        });

        if (event.status === 'failed') {
          get().showToast(
            errText ? `任务失败：${errText}` : '任务处理失败，请查看任务详情',
            'er',
          );
        } else if (event.status === 'completed') {
          const proj = get().projects.find((p) => p.id === event.jobId);
          get().showToast(
            `${proj?.name ?? '字幕任务'} 已完成，已保存在视频旁边`,
            'ok',
          );
        }
        return;
      }

      if (event.type === 'model_download') {
        if (event.modelId === 'runtime:whisper-cli') {
          set({
            whisperCliInstallProgress: Math.round(event.progress),
            whisperCliInstalling: event.status === 'downloading',
          });
          return;
        }
        set((state) => ({
          models: state.models.map((m) =>
            m.id === event.modelId
              ? {
                  ...m,
                  downloadProgress: event.progress,
                  status: event.status,
                  tags:
                    event.status === 'installed'
                      ? [{ label: '已安装', tone: 'mu' }]
                      : event.status === 'downloading'
                        ? [{ label: '下载中', tone: 'ac' }]
                        : m.tags,
                }
              : m,
          ),
        }));
      }
    });

    // Fallback sync timer for live Tauri/HTTP modes:
    // Strictly idle-safe — skips completely when no job is running/queued or window is hidden,
    // and only fetches lightweight listProjects + active getJobDetail (never detectHardware/listModels).
    let syncTimer: number | null = null;
    let syncInFlight = false;
    if (mode !== 'demo' && typeof window !== 'undefined') {
      syncTimer = window.setInterval(async () => {
        if (syncInFlight || document.hidden) return;
        const state = get();
        const hasActive = state.projects.some((p) => p.status === 'running' || p.status === 'queued');
        if (!hasActive) return;
        syncInFlight = true;
        try {
          const latestProjects = await bridge.listProjects();
          const selId = get().selectedJobId;
          const latestDetail = selId ? await bridge.getJobDetail(selId) : null;
          set((prev) => ({
            projects: latestProjects,
            jobDetail: latestDetail ?? prev.jobDetail,
          }));
        } catch {
          // ignore transient poll errors
        } finally {
          syncInFlight = false;
        }
      }, 2000);
    }

    return () => {
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      if (syncTimer !== null) window.clearInterval(syncTimer);
      unsub();
    };
  },

  setActiveView: (view) => set({ activeView: view }),

  setTheme: (mode) => {
    const resolved = resolveTheme(mode);
    document.documentElement.dataset.theme = resolved;
    set((s) => ({ resolvedTheme: resolved, settings: { ...s.settings, theme: mode } }));
    void bridge.updateSettings({ theme: mode });
  },

  toggleTheme: () => {
    const next: ThemeMode = get().resolvedTheme === 'dark' ? 'light' : 'dark';
    get().setTheme(next);
  },

  setCommandPaletteOpen: (open) => set({ commandPaletteOpen: open }),
  setOnboardingOpen: (open) => set({ onboardingOpen: open }),
  triggerNewTaskFocus: () => set((s) => ({ activeView: 'home', dropFlashToken: s.dropFlashToken + 1 })),
  updatePreset: (patch) => set((s) => ({ preset: { ...s.preset, ...patch } })),

  selectJob: async (jobId) => {
    set({ selectedJobId: jobId });
    const detail = await bridge.getJobDetail(jobId);
    set((s) => ({
      jobDetail: detail,
      livePreviewByJob: {
        ...s.livePreviewByJob,
        [jobId]: s.livePreviewByJob[jobId]?.length ? s.livePreviewByJob[jobId] : detail.livePreview,
      },
    }));
  },

  createJobFromPaths: async (paths, url) => {
    const { preset, showToast, selectJob, runtimeMode } = get();
    try {
      const res = await bridge.createJob({
        mediaPaths: paths,
        url: url ?? null,
        sourceLang: preset.sourceLang,
        targetLang: preset.targetLang,
        bilingual: preset.bilingual,
        asrEngine: preset.asrEngine,
        asrModel: preset.asrModel ?? null,
        translatorEngine: preset.translatorEngine,
        translatorProvider: preset.translatorProvider ?? null,
        translatorModel: preset.translatorModel ?? null,
        translationMode: preset.translationMode,
        outputFormat: preset.outputFormat,
      });
      const projects = await bridge.listProjects();
      const newId = res.jobIds[0];
      set({ projects, activeView: 'tasks' });
      if (newId) await selectJob(newId);
      showToast(
        url
          ? `链接已加入队列，正在流式解析…首条字幕约 5 秒后出现`
          : `已添加 ${Math.max(1, paths.length)} 个文件，正在识别…首条字幕约 5 秒后出现`,
        'ok',
      );

      // Quick follow-up refresh for real backends in case job fails immediately (<500ms)
      if (runtimeMode !== 'demo' && newId && typeof window !== 'undefined') {
        window.setTimeout(async () => {
          try {
            const refreshedProjects = await bridge.listProjects();
            const refreshedDetail = await bridge.getJobDetail(newId);
            set((s) => ({
              projects: refreshedProjects,
              jobDetail: s.selectedJobId === newId ? refreshedDetail : s.jobDetail,
            }));
          } catch {
            // ignore
          }
        }, 650);
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      showToast(`创建任务失败：${msg}`, 'er');
    }
  },

  pauseJob: async (jobId) => {
    const updated = await bridge.pauseJob(jobId);
    set((s) => ({
      projects: s.projects.map((p) => (p.id === jobId ? updated : p)),
      jobDetail: s.jobDetail?.project.id === jobId ? { ...s.jobDetail, project: updated } : s.jobDetail,
    }));
    get().showToast(`已暂停 ${updated.name}`, 'ac');
  },

  resumeJob: async (jobId) => {
    const updated = await bridge.resumeJob(jobId);
    set((s) => ({
      projects: s.projects.map((p) => (p.id === jobId ? updated : p)),
      jobDetail: s.jobDetail?.project.id === jobId ? { ...s.jobDetail, project: updated } : s.jobDetail,
    }));
    get().showToast(`已恢复处理 ${updated.name}`, 'ok');
  },

  cancelJob: async (jobId) => {
    const updated = await bridge.cancelJob(jobId);
    set((s) => ({
      projects: s.projects.map((p) => (p.id === jobId ? updated : p)),
      jobDetail: s.jobDetail?.project.id === jobId ? { ...s.jobDetail, project: updated } : s.jobDetail,
    }));
    get().showToast(`已取消任务 ${updated.name}`, 'wa');
  },

  deleteJob: async (jobId) => {
    const target = get().projects.find((p) => p.id === jobId);
    try {
      await bridge.deleteJob(jobId);
      const remaining = get().projects.filter((p) => p.id !== jobId);
      const wasSelected = get().selectedJobId === jobId || get().jobDetail?.project.id === jobId;
      const nextSelectedId = wasSelected ? remaining[0]?.id ?? null : get().selectedJobId;

      set((s) => {
        const nextLive = { ...s.livePreviewByJob };
        delete nextLive[jobId];
        return {
          projects: remaining,
          livePreviewByJob: nextLive,
          selectedJobId: nextSelectedId,
          jobDetail: nextSelectedId ? s.jobDetail : null,
        };
      });

      if (wasSelected && nextSelectedId) {
        await get().selectJob(nextSelectedId);
      }

      get().showToast(target ? `已删除任务 ${target.name}` : '已删除任务', 'ac');
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      get().showToast(`删除任务失败：${msg}`, 'er');
    }
  },

  clearFinishedJobs: async () => {
    try {
      const res = await bridge.clearFinishedJobs();
      if (res.deletedCount === 0) {
        get().showToast('当前没有可清理的已结束任务', 'ac');
        return;
      }
      const remaining = await bridge.listProjects();
      const currentSel = get().selectedJobId;
      const stillExists = currentSel ? remaining.some((p) => p.id === currentSel) : false;
      const nextSelectedId = stillExists ? currentSel : remaining[0]?.id ?? null;

      set((s) => ({
        projects: remaining,
        selectedJobId: nextSelectedId,
        jobDetail: nextSelectedId ? s.jobDetail : null,
      }));

      if (nextSelectedId && !stillExists) {
        await get().selectJob(nextSelectedId);
      }

      get().showToast(`已清理 ${res.deletedCount} 个已结束任务`, 'ok');
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      get().showToast(`清理任务失败：${msg}`, 'er');
    }
  },

  retryJob: async (project) => {
    const { showToast, selectJob, runtimeMode } = get();
    try {
      const isOllama = project.translatorEngine.startsWith('ollama:');
      const res = await bridge.createJob({
        mediaPaths: [project.mediaPath],
        sourceLang: project.sourceLang,
        targetLang: project.targetLang,
        bilingual: project.bilingual,
        asrEngine: project.asrEngine,
        asrModel: project.asrEngine,
        translatorEngine: project.translatorEngine,
        translatorProvider: isOllama ? 'ollama' : null,
        translatorModel: isOllama ? project.translatorEngine.slice('ollama:'.length) : null,
        translationMode: project.translationMode,
        outputFormat: project.outputFormat,
      });
      const projects = await bridge.listProjects();
      const newId = res.jobIds[0];
      set({ projects });
      if (newId) await selectJob(newId);
      showToast(`已重新提交任务 ${project.name}`, 'ok');
      if (runtimeMode !== 'demo' && newId && typeof window !== 'undefined') {
        window.setTimeout(async () => {
          try {
            const refreshedProjects = await bridge.listProjects();
            const refreshedDetail = await bridge.getJobDetail(newId);
            set((s) => ({
              projects: refreshedProjects,
              jobDetail: s.selectedJobId === newId ? refreshedDetail : s.jobDetail,
            }));
          } catch {
            // ignore
          }
        }, 650);
      }
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      showToast(`重试失败：${msg}`, 'er');
    }
  },

  pauseAllRunning: async () => {
    const running = get().projects.filter((p) => p.status === 'running');
    if (running.length === 0) {
      get().showToast('当前没有进行中的任务', 'ac');
      return;
    }
    for (const job of running) {
      await get().pauseJob(job.id);
    }
    get().showToast(`已暂停全部 ${running.length} 个进行中任务`, 'ac');
  },

  openProjectInEditor: async (projectId) => {
    const resp = await bridge.listSegments(projectId);
    set({
      activeView: 'editor',
      activeEditorProjectId: projectId,
      editorDurationSec: resp.durationSec,
      editorWaveformPeaks: resp.waveformPeaks,
      editorSegments: resp.segments,
      editorUndoStack: [],
      editorRedoStack: [],
    });
  },

  updateSegmentLocal: async (segmentId, patch) => {
    const { activeEditorProjectId, editorSegments, editorUndoStack } = get();
    const prevSnapshot = structuredClone(editorSegments);
    set({ editorSaveState: 'saving' });
    const updated = await bridge.updateSegment({
      projectId: activeEditorProjectId,
      segmentId,
      startSec: patch.startSec,
      endSec: patch.endSec,
      sourceText: patch.sourceText,
      targetText: patch.targetText,
    });
    set({
      editorSegments: editorSegments.map((s) => (s.id === segmentId ? updated : s)),
      editorUndoStack: [...editorUndoStack.slice(-39), prevSnapshot],
      editorRedoStack: [],
      editorSaveState: 'saved',
    });
  },

  retranslateSegment: async (segmentId, mode = 'polish') => {
    const { activeEditorProjectId, editorSegments, editorUndoStack, showToast } = get();
    const prevSnapshot = structuredClone(editorSegments);
    const updated = await bridge.retranslateSegment({
      projectId: activeEditorProjectId,
      segmentId,
      mode,
    });
    set({
      editorSegments: editorSegments.map((s) => (s.id === segmentId ? updated : s)),
      editorUndoStack: [...editorUndoStack.slice(-39), prevSnapshot],
      editorRedoStack: [],
    });
    showToast(`已用「${mode === 'polish' ? '精修' : '标准'}模式」重新翻译第 ${updated.index} 条`, 'ok');
  },

  splitSegment: async (segmentId, splitAtSec) => {
    const { activeEditorProjectId, editorSegments, editorUndoStack, showToast } = get();
    const prevSnapshot = structuredClone(editorSegments);
    const next = await bridge.splitSegment({
      projectId: activeEditorProjectId,
      segmentId,
      splitAtSec,
    });
    set({
      editorSegments: next,
      editorUndoStack: [...editorUndoStack.slice(-39), prevSnapshot],
      editorRedoStack: [],
    });
    showToast('已拆分为两条字幕', 'ok');
  },

  mergeWithNextSegment: async (segmentId) => {
    const { activeEditorProjectId, editorSegments, editorUndoStack, showToast } = get();
    const idx = editorSegments.findIndex((s) => s.id === segmentId);
    if (idx < 0 || idx >= editorSegments.length - 1) {
      showToast('已经是最后一条字幕，无法向下合并', 'wa');
      return;
    }
    const prevSnapshot = structuredClone(editorSegments);
    const next = await bridge.mergeSegments({
      projectId: activeEditorProjectId,
      segmentIds: [editorSegments[idx].id, editorSegments[idx + 1].id],
    });
    set({
      editorSegments: next,
      editorUndoStack: [...editorUndoStack.slice(-39), prevSnapshot],
      editorRedoStack: [],
    });
    showToast('已与下一条字幕合并', 'ok');
  },

  bulkReplaceInSegments: async (find, replace, useRegex, targetField) => {
    if (!find) return 0;
    const { editorSegments, editorUndoStack, activeEditorProjectId } = get();
    const matcher = useRegex ? new RegExp(find, 'g') : null;
    let count = 0;
    const prevSnapshot = structuredClone(editorSegments);
    const updatedList: SubtitleSegment[] = [];

    for (const seg of editorSegments) {
      let nextSource = seg.sourceText;
      let nextTarget = seg.targetText;
      let touched = false;

      if (targetField === 'source' || targetField === 'both') {
        const replaced = matcher ? nextSource.replace(matcher, replace) : nextSource.split(find).join(replace);
        if (replaced !== nextSource) {
          nextSource = replaced;
          touched = true;
          count += 1;
        }
      }
      if (targetField === 'target' || targetField === 'both') {
        const replaced = matcher ? nextTarget.replace(matcher, replace) : nextTarget.split(find).join(replace);
        if (replaced !== nextTarget) {
          nextTarget = replaced;
          touched = true;
          count += 1;
        }
      }

      if (touched) {
        const saved = await bridge.updateSegment({
          projectId: activeEditorProjectId,
          segmentId: seg.id,
          sourceText: nextSource,
          targetText: nextTarget,
        });
        updatedList.push(saved);
      } else {
        updatedList.push(seg);
      }
    }

    if (count > 0) {
      set({
        editorSegments: updatedList,
        editorUndoStack: [...editorUndoStack.slice(-39), prevSnapshot],
        editorRedoStack: [],
      });
    }
    return count;
  },

  undoEditor: () => {
    const { editorUndoStack, editorSegments, editorRedoStack, showToast } = get();
    if (editorUndoStack.length === 0) return;
    const prev = editorUndoStack[editorUndoStack.length - 1];
    set({
      editorSegments: prev,
      editorUndoStack: editorUndoStack.slice(0, -1),
      editorRedoStack: [...editorRedoStack, structuredClone(editorSegments)],
    });
    showToast('已撤销上一步编辑', 'ac');
  },

  redoEditor: () => {
    const { editorRedoStack, editorSegments, editorUndoStack, showToast } = get();
    if (editorRedoStack.length === 0) return;
    const next = editorRedoStack[editorRedoStack.length - 1];
    set({
      editorSegments: next,
      editorRedoStack: editorRedoStack.slice(0, -1),
      editorUndoStack: [...editorUndoStack, structuredClone(editorSegments)],
    });
    showToast('已重做编辑', 'ac');
  },

  exportCurrentSubtitles: async (format, bilingual) => {
    const { activeEditorProjectId, projects, showToast } = get();
    const res = await bridge.exportSubtitles({
      projectId: activeEditorProjectId,
      format,
      bilingual,
    });
    const proj = projects.find((p) => p.id === activeEditorProjectId);
    showToast(
      res.message,
      'ok',
      '用 mpv 播放',
      () => {
        void bridge.openInPlayer(proj?.mediaPath ?? 'Lightning_Documentary_4K.mkv', res.outputPath, 'mpv').then((r) => {
          showToast(r.message, 'ok');
        });
      },
    );
  },

  rescanModels: async () => {
    const models = await bridge.rescanModels();
    set({ models });
    const installedCount = models.filter((m) => m.status === 'active' || m.status === 'installed').length;
    get().showToast(`模型扫描完成，共发现 ${installedCount} 个可用本地模型`, 'ok');
  },

  validateWhisperCli: async (path) => {
    const res = await bridge.validateWhisperCli(path);
    set({ whisperCliCheck: res });
    get().showToast(res.valid ? res.message : `路径校验未通过：${res.message}`, res.valid ? 'ok' : 'wa');
    return res;
  },

  installWhisperCli: async (backend) => {
    const hw = get().hardware;
    const chosenBackend =
      backend ??
      (hw.backend === 'vulkan' || hw.gpuName.toLowerCase().includes('amd') || hw.gpuName.toLowerCase().includes('radeon')
        ? 'vulkan'
        : 'auto');
    set({ whisperCliInstalling: true, whisperCliInstallProgress: 5 });
    try {
      const res = await bridge.installWhisperCli(chosenBackend);
      const nextSettings = await bridge.getSettings();
      set({
        whisperCliCheck: res,
        whisperCliInstalling: false,
        whisperCliInstallProgress: res.valid ? 100 : 0,
        settings: res.valid && res.path ? { ...nextSettings, whisperCliPath: res.path } : nextSettings,
      });
      get().showToast(
        res.valid ? `whisper-cli 安装成功，现在可以立即开始本地识别` : `安装失败：${res.message}`,
        res.valid ? 'ok' : 'er',
      );
      return res;
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      const failedCheck: WhisperCliCheck = {
        path: '',
        exists: false,
        isConsoleCli: false,
        valid: false,
        message: `自动安装失败：${msg}`,
      };
      set({
        whisperCliCheck: failedCheck,
        whisperCliInstalling: false,
        whisperCliInstallProgress: 0,
      });
      get().showToast(failedCheck.message, 'er');
      return failedCheck;
    }
  },

  addExtraModelDir: async (dir) => {
    const clean = dir.trim();
    if (!clean) return;
    const current = get().settings.extraModelDirs ?? [];
    if (current.some((d) => d.toLowerCase() === clean.toLowerCase())) {
      get().showToast('该模型目录已存在', 'ac');
      return;
    }
    const nextDirs = [...current, clean];
    await get().updateSettings({ extraModelDirs: nextDirs });
    const models = await bridge.rescanModels();
    set({ models });
    get().showToast(`已添加模型目录 ${clean} 并完成扫描`, 'ok');
  },

  removeExtraModelDir: async (dir) => {
    const current = get().settings.extraModelDirs ?? [];
    const nextDirs = current.filter((d) => d !== dir);
    await get().updateSettings({ extraModelDirs: nextDirs });
    const models = await bridge.rescanModels();
    set({ models });
    get().showToast(`已移除目录 ${dir}`, 'ac');
  },

  downloadModel: async (modelId, mirror) => {
    const updated = await bridge.downloadModel(modelId, mirror);
    set((s) => ({ models: s.models.map((m) => (m.id === modelId ? updated : m)) }));
    get().showToast(`开始后台下载 ${updated.name}（${updated.mirror ?? 'hf-mirror'}）`, 'ac');
  },

  deleteModel: async (modelId) => {
    const updated = await bridge.deleteModel(modelId);
    set((s) => ({ models: s.models.map((m) => (m.id === modelId ? updated : m)) }));
    get().showToast(`已移除本地模型 ${updated.name}`, 'wa');
  },

  setDefaultModel: async (modelId) => {
    const models = await bridge.setDefaultModel(modelId);
    set({ models });
    const chosen = models.find((m) => m.id === modelId);
    if (chosen) {
      get().showToast(`已将 ${chosen.name} 设为默认模型`, 'ok');
    }
  },

  applyHardwareRecommendation: async () => {
    const { hardware } = get();
    const models = await bridge.setDefaultModel(hardware.recommendedAsrModel);
    set((s) => ({
      models,
      preset: {
        ...s.preset,
        asrEngine: 'Whisper large-v3-turbo',
        translatorEngine: 'DeepSeek V3',
      },
    }));
    get().showToast('已一键应用针对当前硬件的推荐配置', 'ok');
  },

  saveProvider: async (id, patch) => {
    const updated = await bridge.saveProvider({ id, ...patch });
    set((s) => ({ providers: s.providers.map((p) => (p.id === id ? updated : p)) }));
    get().showToast(`已保存 ${updated.name} 配置（密钥存入系统凭据管理器）`, 'ok');
  },

  testProvider: async (id) => {
    const res = await bridge.testProvider(id);
    const providers = await bridge.listProviders();
    set({ providers });
    get().showToast(res.message, res.ok ? 'ok' : 'wa');
  },

  moveFailoverPriority: async (id, direction) => {
    const ranked = get()
      .providers.filter((p) => p.failoverPriority !== null)
      .sort((a, b) => (a.failoverPriority ?? 99) - (b.failoverPriority ?? 99));
    const idx = ranked.findIndex((p) => p.id === id);
    if (idx < 0) return;
    const swapIdx = direction === 'up' ? idx - 1 : idx + 1;
    if (swapIdx < 0 || swapIdx >= ranked.length) return;
    const ids = ranked.map((p) => p.id);
    [ids[idx], ids[swapIdx]] = [ids[swapIdx], ids[idx]];
    const nextProviders = await bridge.updateFailoverOrder(ids);
    set({ providers: nextProviders });
    get().showToast('已更新故障转移优先级顺序', 'ok');
  },

  upsertGlossaryTerm: async (source, target, scope, origin = 'manual', doNotTranslate = false) => {
    await bridge.upsertGlossaryTerm({ source, target, scope, origin, doNotTranslate });
    const resp = await bridge.listGlossary();
    set({ glossaryTerms: resp.terms, glossarySuggestions: resp.suggestions });
    get().showToast(`已添加术语「${source} → ${target}」`, 'ok');
  },

  deleteGlossaryTerm: async (id) => {
    await bridge.deleteGlossaryTerm(id);
    set((s) => ({ glossaryTerms: s.glossaryTerms.filter((t) => t.id !== id) }));
    get().showToast('已删除术语', 'ac');
  },

  acceptGlossarySuggestion: async (suggestionId) => {
    const sug = get().glossarySuggestions.find((x) => x.id === suggestionId);
    if (!sug) return;
    bridge.dismissGlossarySuggestion(suggestionId);
    await bridge.upsertGlossaryTerm({
      source: sug.source,
      target: sug.target,
      scope: sug.projectId,
      origin: 'ai',
    });
    const resp = await bridge.listGlossary();
    set({ glossaryTerms: resp.terms, glossarySuggestions: resp.suggestions });
    get().showToast(`已采纳 AI 术语「${sug.source} → ${sug.target}」`, 'ok');
  },

  dismissGlossarySuggestion: (suggestionId) => {
    bridge.dismissGlossarySuggestion(suggestionId);
    set((s) => ({
      glossarySuggestions: s.glossarySuggestions.filter((x) => x.id !== suggestionId),
    }));
  },

  importGlossaryCsv: async (csv) => {
    const added = await bridge.importGlossaryCsv(csv, 'global');
    const resp = await bridge.listGlossary();
    set({ glossaryTerms: resp.terms, glossarySuggestions: resp.suggestions });
    get().showToast(`已成功导入 ${added.length} 条术语`, 'ok');
    return added.length;
  },

  updateSettings: async (patch) => {
    const next = await bridge.updateSettings(patch);
    const resolvedTheme = resolveTheme(next.theme);
    document.documentElement.dataset.theme = resolvedTheme;
    set({ settings: next, resolvedTheme });
  },

  markAllNotificationsRead: () => {
    set((s) => ({
      notifications: s.notifications.map((n) => ({ ...n, read: true })),
    }));
  },

  showToast: (text, tone = 'ok', actionLabel, onAction) => {
    toastSeq += 1;
    const id = toastSeq;
    set({ toast: { id, text, tone, actionLabel, onAction } });
    if (toastTimer !== null) window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => {
      if (get().toast?.id === id) {
        set({ toast: null });
      }
    }, actionLabel ? 4200 : 2800);
  },

  dismissToast: () => set({ toast: null }),
}));
