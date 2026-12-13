import type {
  AppSettings,
  ClearJobsResponse,
  CloudProvider,
  CreateJobRequest,
  CreateJobResponse,
  DeleteJobResponse,
  EngineEvent,
  ExportDiagnosticsResponse,
  ExportSubtitlesRequest,
  ExportSubtitlesResponse,
  GlossarySuggestion,
  GlossaryTerm,
  HardwareProfile,
  JobDetail,
  ListGlossaryResponse,
  ListSegmentsResponse,
  LocalModel,
  MergeSegmentsRequest,
  PickMediaFilesResponse,
  PickPathResponse,
  ProjectSummary,
  RetranslateSegmentRequest,
  RuntimeMode,
  SaveProviderRequest,
  SplitSegmentRequest,
  StageProgress,
  SubtitleSegment,
  TestProviderResponse,
  UpdateSegmentRequest,
  UpsertGlossaryTermRequest,
  WhisperCliCheck,
} from '../types/subforge';
import {
  buildDemoSegments,
  buildDemoWaveform,
  DEFAULT_SETTINGS,
  DEMO_EDITOR_DURATION_SEC,
  DEMO_GLOSSARY_SUGGESTIONS,
  DEMO_GLOSSARY_TERMS,
  DEMO_HARDWARE,
  DEMO_MODELS,
  DEMO_PROJECTS,
  DEMO_PROVIDERS,
  DEMO_RECOVERY_LOGS,
} from './demoData';

const HTTP_BASE = 'http://127.0.0.1:47823';
const WS_URL = 'ws://127.0.0.1:47823/ws/events';
const SETTINGS_STORAGE_KEY = 'subforge.settings.v1';

export type TauriCommandName =
  | 'detect_hardware'
  | 'list_projects'
  | 'create_job'
  | 'pause_job'
  | 'resume_job'
  | 'cancel_job'
  | 'delete_job'
  | 'clear_finished_jobs'
  | 'get_job_detail'
  | 'list_segments'
  | 'update_segment'
  | 'retranslate_segment'
  | 'split_segment'
  | 'merge_segments'
  | 'export_subtitles'
  | 'list_models'
  | 'rescan_models'
  | 'validate_whisper_cli'
  | 'install_whisper_cli'
  | 'download_model'
  | 'delete_model'
  | 'set_default_model'
  | 'list_providers'
  | 'save_provider'
  | 'test_provider'
  | 'update_failover_order'
  | 'list_glossary'
  | 'upsert_glossary_term'
  | 'delete_glossary_term'
  | 'import_glossary_csv'
  | 'get_settings'
  | 'update_settings'
  | 'pick_media_files'
  | 'pick_executable_file'
  | 'pick_directory'
  | 'open_in_player'
  | 'export_diagnostics';

export const ENGINE_EVENT_CHANNEL = 'engine:event';

function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

class DemoStateStore {
  hardware: HardwareProfile = structuredClone(DEMO_HARDWARE);
  projects: ProjectSummary[] = structuredClone(DEMO_PROJECTS);
  segmentsByProject = new Map<string, SubtitleSegment[]>();
  models: LocalModel[] = structuredClone(DEMO_MODELS);
  providers: CloudProvider[] = structuredClone(DEMO_PROVIDERS);
  glossaryTerms: GlossaryTerm[] = structuredClone(DEMO_GLOSSARY_TERMS);
  glossarySuggestions: GlossarySuggestion[] = structuredClone(DEMO_GLOSSARY_SUGGESTIONS);
  settings: AppSettings;
  listeners = new Set<(event: EngineEvent) => void>();
  private simTimer: number | null = null;
  private liveCounter = 0;

  constructor() {
    this.settings = this.loadSettings();
    for (const p of this.projects) {
      this.segmentsByProject.set(p.id, buildDemoSegments(p.id));
    }
  }

  private loadSettings(): AppSettings {
    if (typeof window === 'undefined') return structuredClone(DEFAULT_SETTINGS);
    try {
      const raw = window.localStorage.getItem(SETTINGS_STORAGE_KEY);
      if (raw) return { ...DEFAULT_SETTINGS, ...JSON.parse(raw) };
    } catch {
      // ignore storage errors
    }
    return structuredClone(DEFAULT_SETTINGS);
  }

  saveSettings(next: Partial<AppSettings>): AppSettings {
    this.settings = { ...this.settings, ...next };
    try {
      window.localStorage.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(this.settings));
    } catch {
      // ignore storage errors
    }
    return structuredClone(this.settings);
  }

  emit(event: EngineEvent) {
    this.listeners.forEach((fn) => fn(event));
  }

  ensureSimulationRunning() {
    if (this.simTimer !== null || typeof window === 'undefined') return;
    this.simTimer = window.setInterval(() => {
      const running = this.projects.find((p) => p.status === 'running');
      const gpu = Math.max(58, Math.min(94, 72 + Math.round((Math.random() - 0.35) * 20)));
      const vram = Number((4.9 + Math.random() * 0.7).toFixed(1));
      this.hardware.gpuUtilizationPct = gpu;
      this.hardware.vramUsedGb = vram;

      this.emit({
        type: 'telemetry',
        gpuUtilizationPct: gpu,
        vramUsedGb: vram,
        vramTotalGb: this.hardware.vramTotalGb,
        apiConcurrency: 10 + Math.floor(Math.random() * 5),
        apiMaxConcurrency: 16,
      });

      if (running) {
        const stages: [number, number, number, number, number] = [...running.stages];
        if (stages[2] < 99) {
          stages[2] = Math.min(99, stages[2] + 1);
          stages[3] = Math.min(98, stages[3] + 1);
        } else {
          stages[2] = 68;
          stages[3] = 60;
        }
        const total = Math.round(stages[0] * 0.05 + stages[1] * 0.45 + stages[2] * 0.35 + stages[3] * 0.15);
        running.stages = stages;
        running.progress = total;
        running.updatedAtLabel = `处理中 ${total}%`;
        running.completedSegments = Math.min(running.segmentCount, running.completedSegments + 3);
        running.costRmb = Number((running.costRmb + 0.003).toFixed(3));
        running.etaSec = Math.max(12, Math.round(((100 - total) / 32) * 80));

        this.emit({
          type: 'job_progress',
          jobId: running.id,
          progress: running.progress,
          stages: running.stages,
          speedMultiplier: running.speedMultiplier,
          etaSec: running.etaSec,
          completedSegments: running.completedSegments,
          segmentCount: running.segmentCount,
          costRmb: running.costRmb,
        });

        const segs = this.segmentsByProject.get(running.id) ?? buildDemoSegments(running.id);
        const sample = segs[this.liveCounter % segs.length];
        this.liveCounter += 1;
        this.emit({
          type: 'segment_preview',
          jobId: running.id,
          segment: {
            id: `live-${running.id}-${this.liveCounter}`,
            index: running.completedSegments,
            startSec: 612 + this.liveCounter * 3.7,
            endSec: 615.2 + this.liveCounter * 3.7,
            sourceText: sample.sourceText,
            targetText: sample.targetText,
          },
        });
      }

      // Advance any downloading model
      for (const m of this.models) {
        if (m.status === 'downloading') {
          m.downloadProgress = Math.min(100, m.downloadProgress + 2);
          if (m.downloadProgress >= 100) {
            m.status = 'installed';
            m.tags = [{ label: '已安装', tone: 'mu' }];
          }
          this.emit({
            type: 'model_download',
            modelId: m.id,
            progress: m.downloadProgress,
            status: m.status,
          });
        }
      }
    }, 1800);
  }
}

const demoStore = new DemoStateStore();

function buildStagesForProject(project: ProjectSummary): StageProgress[] {
  const labels: Array<{ key: StageProgress['key']; label: string; detail: (p: number) => string }> = [
    { key: 'extract', label: '提取音频', detail: (p) => (p >= 100 ? '0:04 · 流式解码' : p > 0 ? 'FFmpeg 管道解码中' : '等待中') },
    { key: 'asr', label: '语音识别', detail: (p) => (p >= 100 ? '1:52 · 跳过 18% 静音' : p > 0 ? `${project.asrEngine} 推理中` : '等待中') },
    { key: 'translate', label: '翻译', detail: (p) => (p >= 100 ? `${project.translatorEngine} · 完成` : p > 0 ? `${project.translatorEngine} · 并发 12` : '等待中') },
    { key: 'layout_qa', label: '排版质检', detail: (p) => (p >= 100 ? '行长 / CPS 已通过' : p > 0 ? '与翻译同步进行' : '等待中') },
    { key: 'export', label: '导出', detail: (p) => (p >= 100 ? `已输出 ${project.outputFormat.toUpperCase()}` : p > 0 ? '原子写入字幕文件' : '等待中') },
  ];

  return labels.map((meta, idx) => {
    const progress = project.stages[idx] ?? 0;
    const status =
      progress >= 100
        ? 'done'
        : progress > 0
          ? 'running'
          : project.status === 'failed'
            ? 'failed'
            : 'pending';
    return {
      key: meta.key,
      label: meta.label,
      progress,
      status,
      detail: meta.detail(progress),
    };
  });
}

class SubForgeBridge {
  private mode: RuntimeMode = isTauriRuntime() ? 'tauri' : 'demo';
  private probedHttp = false;

  getRuntimeMode(): RuntimeMode {
    return this.mode;
  }

  async detectRuntime(): Promise<RuntimeMode> {
    if (isTauriRuntime()) {
      this.mode = 'tauri';
      return this.mode;
    }
    if (!this.probedHttp) {
      this.probedHttp = true;
      try {
        const ctrl = new AbortController();
        const timer = window.setTimeout(() => ctrl.abort(), 600);
        const res = await fetch(`${HTTP_BASE}/api/health`, { signal: ctrl.signal });
        window.clearTimeout(timer);
        if (res.ok) {
          this.mode = 'http';
          return this.mode;
        }
      } catch {
        // Standalone browser demo mode
      }
    }
    this.mode = 'demo';
    return this.mode;
  }

  private async invokeTauri<T>(command: TauriCommandName, args?: Record<string, unknown>): Promise<T> {
    const { invoke } = await import('@tauri-apps/api/core');
    return invoke<T>(command, args);
  }

  private async invokeHttp<T>(path: string, init?: RequestInit): Promise<T> {
    const res = await fetch(`${HTTP_BASE}${path}`, {
      headers: { 'Content-Type': 'application/json', ...(init?.headers ?? {}) },
      ...init,
    });
    if (!res.ok) {
      throw new Error(`HTTP ${res.status}: ${await res.text()}`);
    }
    return (await res.json()) as T;
  }

  private async call<T>(
    command: TauriCommandName,
    args: Record<string, unknown> | undefined,
    httpCall: (() => Promise<T>) | null,
    demoCall: () => T | Promise<T>,
  ): Promise<T> {
    await this.detectRuntime();
    if (this.mode === 'tauri') {
      return this.invokeTauri<T>(command, args);
    }
    if (this.mode === 'http' && httpCall) {
      try {
        return await httpCall();
      } catch {
        // Gracefully degrade to demo fallback if a local server route isn't mounted yet
      }
    }
    return await demoCall();
  }

  async subscribeEvents(handler: (event: EngineEvent) => void): Promise<() => void> {
    await this.detectRuntime();

    if (this.mode === 'tauri') {
      const { listen } = await import('@tauri-apps/api/event');
      const unlisten = await listen<EngineEvent>(ENGINE_EVENT_CHANNEL, (ev) => {
        handler(ev.payload);
      });
      return unlisten;
    }

    if (this.mode === 'http' && typeof WebSocket !== 'undefined') {
      try {
        const ws = new WebSocket(WS_URL);
        ws.onmessage = (ev) => {
          try {
            handler(JSON.parse(String(ev.data)) as EngineEvent);
          } catch {
            // ignore malformed event frames
          }
        };
        return () => ws.close();
      } catch {
        // fall through to demo events
      }
    }

    demoStore.listeners.add(handler);
    demoStore.ensureSimulationRunning();
    return () => {
      demoStore.listeners.delete(handler);
    };
  }

  // ---- Hardware ----
  detectHardware(): Promise<HardwareProfile> {
    return this.call(
      'detect_hardware',
      undefined,
      () => this.invokeHttp<HardwareProfile>('/api/hardware'),
      () => structuredClone(demoStore.hardware),
    );
  }

  // ---- Projects & Jobs ----
  listProjects(): Promise<ProjectSummary[]> {
    return this.call(
      'list_projects',
      undefined,
      () => this.invokeHttp<ProjectSummary[]>('/api/jobs'),
      () => structuredClone(demoStore.projects),
    );
  }

  createJob(request: CreateJobRequest): Promise<CreateJobResponse> {
    return this.call(
      'create_job',
      { request },
      () =>
        this.invokeHttp<CreateJobResponse>('/api/jobs', {
          method: 'POST',
          body: JSON.stringify(request),
        }),
      () => {
        const gradients = [
          'linear-gradient(135deg,#1E1B4B,#4C1D95 60%,#0EA5E9)',
          'linear-gradient(135deg,#0F172A,#1D4ED8 55%,#38BDF8)',
          'linear-gradient(135deg,#1F1638,#6D28D9 55%,#EC4899)',
          'linear-gradient(135deg,#052e2b,#047857 55%,#34d399)',
        ];
        const items = request.mediaPaths.length
          ? request.mediaPaths
          : [request.url || 'Sample_Video_Demo.mp4'];

        const created: ProjectSummary[] = items.map((rawPath, idx) => {
          const cleanName = rawPath.split(/[/\\]/).pop() || `Video_${Date.now()}.mp4`;
          const id = `proj-${Date.now()}-${idx}`;
          const proj: ProjectSummary = {
            id,
            name: cleanName,
            mediaPath: rawPath,
            durationSec: 1840,
            sourceLang: request.sourceLang,
            targetLang: request.targetLang,
            bilingual: request.bilingual,
            asrEngine: request.asrEngine,
            translatorEngine: request.translatorEngine,
            translationMode: request.translationMode,
            outputFormat: request.outputFormat,
            status: 'running',
            progress: 12,
            stages: [100, 18, 4, 0, 0],
            speedMultiplier: 29,
            etaSec: 125,
            costRmb: 0.02,
            estimatedCostRmb: 0.24,
            cacheHitPct: 18,
            segmentCount: 410,
            completedSegments: 24,
            thumbnailGradient: gradients[(demoStore.projects.length + idx) % gradients.length],
            updatedAtLabel: '处理中 12%',
            createdAt: new Date().toISOString(),
          };
          demoStore.projects.unshift(proj);
          demoStore.segmentsByProject.set(id, buildDemoSegments(id));
          return structuredClone(proj);
        });
        return { jobIds: created.map((p) => p.id), projects: created };
      },
    );
  }

  pauseJob(jobId: string): Promise<ProjectSummary> {
    return this.call(
      'pause_job',
      { jobId },
      () => this.invokeHttp<ProjectSummary>(`/api/jobs/${encodeURIComponent(jobId)}/pause`, { method: 'POST' }),
      () => {
        const proj = demoStore.projects.find((p) => p.id === jobId);
        if (!proj) throw new Error('Job not found');
        proj.status = 'paused';
        proj.updatedAtLabel = `已暂停 ${proj.progress}%`;
        return structuredClone(proj);
      },
    );
  }

  resumeJob(jobId: string): Promise<ProjectSummary> {
    return this.call(
      'resume_job',
      { jobId },
      () => this.invokeHttp<ProjectSummary>(`/api/jobs/${encodeURIComponent(jobId)}/resume`, { method: 'POST' }),
      () => {
        const proj = demoStore.projects.find((p) => p.id === jobId);
        if (!proj) throw new Error('Job not found');
        proj.status = 'running';
        proj.updatedAtLabel = `处理中 ${proj.progress}%`;
        return structuredClone(proj);
      },
    );
  }

  cancelJob(jobId: string): Promise<ProjectSummary> {
    return this.call(
      'cancel_job',
      { jobId },
      () => this.invokeHttp<ProjectSummary>(`/api/jobs/${encodeURIComponent(jobId)}/cancel`, { method: 'POST' }),
      () => {
        const proj = demoStore.projects.find((p) => p.id === jobId);
        if (!proj) throw new Error('Job not found');
        proj.status = 'cancelled';
        proj.updatedAtLabel = '已取消';
        return structuredClone(proj);
      },
    );
  }

  deleteJob(jobId: string): Promise<DeleteJobResponse> {
    return this.call(
      'delete_job',
      { jobId },
      () =>
        this.invokeHttp<DeleteJobResponse>(`/api/jobs/${encodeURIComponent(jobId)}`, {
          method: 'DELETE',
        }),
      () => {
        const before = demoStore.projects.length;
        demoStore.projects = demoStore.projects.filter((p) => p.id !== jobId);
        demoStore.segmentsByProject.delete(jobId);
        return { deleted: demoStore.projects.length < before };
      },
    );
  }

  clearFinishedJobs(): Promise<ClearJobsResponse> {
    return this.call(
      'clear_finished_jobs',
      undefined,
      async () => {
        const raw = await this.invokeHttp<{ deletedCount?: number; deleted_count?: number }>(
          '/api/jobs/clear',
          { method: 'POST' },
        );
        return { deletedCount: raw.deletedCount ?? raw.deleted_count ?? 0 };
      },
      () => {
        const isFinished = (status: ProjectSummary['status']) =>
          status === 'completed' || status === 'failed' || status === 'cancelled';
        const removed = demoStore.projects.filter((p) => isFinished(p.status));
        demoStore.projects = demoStore.projects.filter((p) => !isFinished(p.status));
        for (const p of removed) {
          demoStore.segmentsByProject.delete(p.id);
        }
        return { deletedCount: removed.length };
      },
    );
  }

  getJobDetail(jobId: string): Promise<JobDetail> {
    return this.call(
      'get_job_detail',
      { jobId },
      () => this.invokeHttp<JobDetail>(`/api/jobs/${encodeURIComponent(jobId)}`),
      () => {
        const project = demoStore.projects.find((p) => p.id === jobId) ?? demoStore.projects[0];
        const segs = demoStore.segmentsByProject.get(project.id) ?? buildDemoSegments(project.id);
        return {
          project: structuredClone(project),
          stages: buildStagesForProject(project),
          telemetry: {
            gpuUtilizationPct: demoStore.hardware.gpuUtilizationPct,
            vramUsedGb: demoStore.hardware.vramUsedGb,
            vramTotalGb: demoStore.hardware.vramTotalGb,
            apiConcurrency: 12,
            apiMaxConcurrency: 16,
            costRmb: project.costRmb,
            estimatedCostRmb: project.estimatedCostRmb,
            cacheHitPct: project.cacheHitPct,
          },
          livePreview: segs.slice(0, 6).reverse().map((s, i) => ({
            id: `init-${project.id}-${i}`,
            index: Math.max(1, project.completedSegments - i),
            startSec: 612 + (6 - i) * 3.7,
            endSec: 615.2 + (6 - i) * 3.7,
            sourceText: s.sourceText,
            targetText: s.targetText,
          })),
          recoveryLogs: structuredClone(DEMO_RECOVERY_LOGS),
          summaryLine:
            'VAD 已跳过 18% 静音 · 检测到 2 处疑似幻觉已自动重识别 · 遇到 1 次 429 限流，已自动降低并发并恢复',
        };
      },
    );
  }

  // ---- Subtitle Editor ----
  listSegments(projectId: string): Promise<ListSegmentsResponse> {
    return this.call(
      'list_segments',
      { projectId },
      () => this.invokeHttp<ListSegmentsResponse>(`/api/projects/${encodeURIComponent(projectId)}/segments`),
      () => {
        const segs = demoStore.segmentsByProject.get(projectId) ?? buildDemoSegments(projectId);
        demoStore.segmentsByProject.set(projectId, segs);
        return {
          projectId,
          durationSec: DEMO_EDITOR_DURATION_SEC,
          waveformPeaks: buildDemoWaveform(segs, DEMO_EDITOR_DURATION_SEC),
          segments: structuredClone(segs),
        };
      },
    );
  }

  updateSegment(request: UpdateSegmentRequest): Promise<SubtitleSegment> {
    return this.call(
      'update_segment',
      { request },
      () =>
        this.invokeHttp<SubtitleSegment>(
          `/api/projects/${encodeURIComponent(request.projectId)}/segments/${encodeURIComponent(request.segmentId)}`,
          { method: 'PATCH', body: JSON.stringify(request) },
        ),
      () => {
        const segs = demoStore.segmentsByProject.get(request.projectId) ?? [];
        const seg = segs.find((s) => s.id === request.segmentId);
        if (!seg) throw new Error('Segment not found');
        if (request.startSec !== undefined) seg.startSec = Number(request.startSec.toFixed(2));
        if (request.endSec !== undefined) seg.endSec = Number(request.endSec.toFixed(2));
        if (request.sourceText !== undefined) seg.sourceText = request.sourceText;
        if (request.targetText !== undefined) seg.targetText = request.targetText;
        const dur = Math.max(0.4, seg.endSec - seg.startSec);
        seg.cps = Number((seg.targetText.length / dur).toFixed(1));
        seg.qaFlags = seg.qaFlags.filter((f) => f.code !== 'cps_high');
        if (seg.cps > 17) {
          seg.qaFlags.push({ code: 'cps_high', label: '阅读过快', severity: 'warning' });
        }
        return structuredClone(seg);
      },
    );
  }

  retranslateSegment(request: RetranslateSegmentRequest): Promise<SubtitleSegment> {
    return this.call(
      'retranslate_segment',
      { request },
      () =>
        this.invokeHttp<SubtitleSegment>(
          `/api/projects/${encodeURIComponent(request.projectId)}/segments/${encodeURIComponent(request.segmentId)}/retranslate`,
          { method: 'POST', body: JSON.stringify(request) },
        ),
      () => {
        const segs = demoStore.segmentsByProject.get(request.projectId) ?? [];
        const seg = segs.find((s) => s.id === request.segmentId);
        if (!seg) throw new Error('Segment not found');
        const polishedMap: Record<number, string> = {
          4: '直到 1752 年，本杰明·富兰克林放飞了那只载入史册的风筝，',
          8: '微小的冰晶随上升气流攀升，较重的霰粒则穿行其间向下坠落。',
        };
        seg.targetText = polishedMap[seg.index] ?? `${seg.targetText.replace(/（精修）$/, '')}`;
        seg.confidence = 0.98;
        seg.qaFlags = seg.qaFlags.filter((f) => f.code !== 'low_confidence');
        return structuredClone(seg);
      },
    );
  }

  splitSegment(request: SplitSegmentRequest): Promise<SubtitleSegment[]> {
    return this.call(
      'split_segment',
      { request },
      () =>
        this.invokeHttp<SubtitleSegment[]>(
          `/api/projects/${encodeURIComponent(request.projectId)}/segments/${encodeURIComponent(request.segmentId)}/split`,
          { method: 'POST', body: JSON.stringify(request) },
        ),
      () => {
        const segs = demoStore.segmentsByProject.get(request.projectId) ?? [];
        const idx = segs.findIndex((s) => s.id === request.segmentId);
        if (idx < 0) throw new Error('Segment not found');
        const orig = segs[idx];
        const mid = Number(((request.splitAtSec ?? (orig.startSec + orig.endSec) / 2)).toFixed(2));
        const splitText = (txt: string): [string, string] => {
          const half = Math.ceil(txt.length / 2);
          return [txt.slice(0, half).trim(), txt.slice(half).trim()];
        };
        const [s1, s2] = splitText(orig.sourceText);
        const [t1, t2] = splitText(orig.targetText);
        const first: SubtitleSegment = { ...orig, endSec: mid, sourceText: s1, targetText: t1 };
        const second: SubtitleSegment = {
          ...orig,
          id: `${orig.id}-b-${Date.now()}`,
          startSec: mid,
          sourceText: s2 || orig.sourceText,
          targetText: t2 || orig.targetText,
          qaFlags: [],
        };
        segs.splice(idx, 1, first, second);
        segs.forEach((s, i) => {
          s.index = i + 1;
        });
        return structuredClone(segs);
      },
    );
  }

  mergeSegments(request: MergeSegmentsRequest): Promise<SubtitleSegment[]> {
    return this.call(
      'merge_segments',
      { request },
      () =>
        this.invokeHttp<SubtitleSegment[]>(
          `/api/projects/${encodeURIComponent(request.projectId)}/segments/merge`,
          { method: 'POST', body: JSON.stringify(request) },
        ),
      () => {
        const segs = demoStore.segmentsByProject.get(request.projectId) ?? [];
        const i1 = segs.findIndex((s) => s.id === request.segmentIds[0]);
        const i2 = segs.findIndex((s) => s.id === request.segmentIds[1]);
        if (i1 < 0 || i2 < 0) throw new Error('Segments not found');
        const [a, b] = i1 < i2 ? [segs[i1], segs[i2]] : [segs[i2], segs[i1]];
        const merged: SubtitleSegment = {
          ...a,
          endSec: Math.max(a.endSec, b.endSec),
          sourceText: `${a.sourceText} ${b.sourceText}`.trim(),
          targetText: `${a.targetText} ${b.targetText}`.trim(),
          qaFlags: [...a.qaFlags],
        };
        const low = Math.min(i1, i2);
        segs.splice(low, 2, merged);
        segs.forEach((s, i) => {
          s.index = i + 1;
        });
        return structuredClone(segs);
      },
    );
  }

  exportSubtitles(request: ExportSubtitlesRequest): Promise<ExportSubtitlesResponse> {
    return this.call(
      'export_subtitles',
      { request },
      () =>
        this.invokeHttp<ExportSubtitlesResponse>(
          `/api/projects/${encodeURIComponent(request.projectId)}/export`,
          { method: 'POST', body: JSON.stringify(request) },
        ),
      () => {
        const proj = demoStore.projects.find((p) => p.id === request.projectId);
        const segs = demoStore.segmentsByProject.get(request.projectId) ?? [];
        const base = (proj?.name ?? 'SubForge_Export').replace(/\.[^.]+$/, '');
        const extMap: Record<ExportSubtitlesRequest['format'], string> = {
          srt: 'zh-en.srt',
          ass: 'zh-en.ass',
          vtt: 'zh-en.vtt',
          lrc: 'zh.lrc',
          txt: 'zh.txt',
          mkv_soft: 'subtitled.mkv',
          mp4_hard: 'burned.mp4',
        };
        const outputPath = request.outputPath || `D:\\Videos\\${base}.${extMap[request.format]}`;
        return {
          outputPath,
          format: request.format,
          segmentCount: segs.length,
          message: `已导出 ${base}.${extMap[request.format]}，保存在视频旁边，播放器将自动加载`,
        };
      },
    );
  }

  // ---- Models ----
  listModels(): Promise<LocalModel[]> {
    return this.call(
      'list_models',
      undefined,
      () => this.invokeHttp<LocalModel[]>('/api/models'),
      () => structuredClone(demoStore.models),
    );
  }

  rescanModels(): Promise<LocalModel[]> {
    return this.call(
      'rescan_models',
      undefined,
      () => this.invokeHttp<LocalModel[]>('/api/models/rescan', { method: 'POST' }),
      () => structuredClone(demoStore.models),
    );
  }

  validateWhisperCli(path: string): Promise<WhisperCliCheck> {
    return this.call(
      'validate_whisper_cli',
      { path },
      () =>
        this.invokeHttp<WhisperCliCheck>('/api/models/validate-whisper-cli', {
          method: 'POST',
          body: JSON.stringify({ path }),
        }),
      () => {
        const trimmed = path.trim();
        if (!trimmed) {
          return {
            path: '',
            exists: false,
            isConsoleCli: false,
            valid: false,
            message: '未配置 whisper-cli.exe 路径，将尝试从系统 PATH 自动查找',
          };
        }
        const lower = trimmed.toLowerCase();
        if (lower.endsWith('\\whisper.exe') || lower === 'whisper.exe') {
          return {
            path: trimmed,
            exists: true,
            isConsoleCli: false,
            valid: false,
            message:
              '检测到这是 Windows 桌面 GUI 应用（wxWidgets），不是命令行 whisper-cli.exe，直接调用会挂起。请下载官方 whisper.cpp Vulkan/CUDA 发行版中的 whisper-cli.exe。',
          };
        }
        return {
          path: trimmed,
          exists: true,
          isConsoleCli: true,
          valid: true,
          message: '检测通过：有效的控制台 CLI（whisper.cpp CUI 可执行文件）',
        };
      },
    );
  }

  installWhisperCli(backend?: string): Promise<WhisperCliCheck> {
    return this.call(
      'install_whisper_cli',
      { backend: backend ?? null },
      () =>
        this.invokeHttp<WhisperCliCheck>('/api/models/install-whisper-cli', {
          method: 'POST',
          body: JSON.stringify({ backend: backend ?? null }),
        }),
      async () => {
        for (const pct of [18, 45, 76, 100]) {
          demoStore.emit({
            type: 'model_download',
            modelId: 'runtime:whisper-cli',
            progress: pct,
            status: pct >= 100 ? 'installed' : 'downloading',
          });
          await new Promise((r) => setTimeout(r, 220));
        }
        const installedPath = 'C:\\Users\\Administrator\\AppData\\Local\\SubForge\\bin\\whisper-cpp\\whisper-cli.exe';
        demoStore.saveSettings({ whisperCliPath: installedPath });
        return {
          path: installedPath,
          exists: true,
          isConsoleCli: true,
          valid: true,
          message: `已自动下载并安装 whisper-cli.exe（${backend ?? 'vulkan'} 加速），校验通过`,
        };
      },
    );
  }

  downloadModel(modelId: string, mirror?: 'huggingface' | 'hf-mirror' | 'modelscope'): Promise<LocalModel> {
    return this.call(
      'download_model',
      { modelId, mirror },
      () =>
        this.invokeHttp<LocalModel>(`/api/models/${encodeURIComponent(modelId)}/download`, {
          method: 'POST',
          body: JSON.stringify({ mirror }),
        }),
      () => {
        const model = demoStore.models.find((m) => m.id === modelId);
        if (!model) throw new Error('Model not found');
        model.status = 'downloading';
        model.downloadProgress = Math.max(8, model.downloadProgress);
        model.mirror = mirror ?? demoStore.settings.preferredMirror;
        model.tags = [{ label: '下载中', tone: 'ac' }];
        return structuredClone(model);
      },
    );
  }

  deleteModel(modelId: string): Promise<LocalModel> {
    return this.call(
      'delete_model',
      { modelId },
      () => this.invokeHttp<LocalModel>(`/api/models/${encodeURIComponent(modelId)}`, { method: 'DELETE' }),
      () => {
        const model = demoStore.models.find((m) => m.id === modelId);
        if (!model) throw new Error('Model not found');
        model.status = 'available';
        model.downloadProgress = 0;
        model.tags = [];
        return structuredClone(model);
      },
    );
  }

  setDefaultModel(modelId: string): Promise<LocalModel[]> {
    return this.call(
      'set_default_model',
      { modelId },
      () =>
        this.invokeHttp<LocalModel[]>(`/api/models/${encodeURIComponent(modelId)}/default`, {
          method: 'POST',
        }),
      () => {
        const target = demoStore.models.find((m) => m.id === modelId);
        if (!target) throw new Error('Model not found');
        for (const m of demoStore.models) {
          if (m.category === target.category && m.status === 'active') {
            m.status = 'installed';
            m.tags = [{ label: '已安装', tone: 'mu' }];
          }
        }
        target.status = 'active';
        target.tags = [{ label: '使用中', tone: 'ok' }];
        return structuredClone(demoStore.models);
      },
    );
  }

  // ---- Providers ----
  listProviders(): Promise<CloudProvider[]> {
    return this.call(
      'list_providers',
      undefined,
      () => this.invokeHttp<CloudProvider[]>('/api/providers'),
      () => structuredClone(demoStore.providers),
    );
  }

  saveProvider(request: SaveProviderRequest): Promise<CloudProvider> {
    return this.call(
      'save_provider',
      { request },
      () =>
        this.invokeHttp<CloudProvider>(`/api/providers/${encodeURIComponent(request.id)}`, {
          method: 'PUT',
          body: JSON.stringify(request),
        }),
      () => {
        const prov = demoStore.providers.find((p) => p.id === request.id);
        if (!prov) throw new Error('Provider not found');
        if (request.model !== undefined) prov.model = request.model;
        if (request.baseUrl !== undefined) prov.baseUrl = request.baseUrl;
        if (request.enabled !== undefined) prov.enabled = request.enabled;
        if (request.apiKey && request.apiKey.trim().length > 0) {
          prov.hasApiKey = true;
          prov.status = 'healthy';
          prov.statusLabel = '正常';
          prov.latencyMs = prov.latencyMs ?? 410;
        }
        return structuredClone(prov);
      },
    );
  }

  testProvider(providerId: string): Promise<TestProviderResponse> {
    return this.call(
      'test_provider',
      { providerId },
      () =>
        this.invokeHttp<TestProviderResponse>(`/api/providers/${encodeURIComponent(providerId)}/test`, {
          method: 'POST',
        }),
      async () => {
        await new Promise((r) => setTimeout(r, 380));
        const prov = demoStore.providers.find((p) => p.id === providerId);
        if (!prov) throw new Error('Provider not found');
        if (!prov.hasApiKey) {
          return {
            id: prov.id,
            ok: false,
            latencyMs: null,
            status: 'unconfigured',
            message: `${prov.name} 尚未配置 API Key`,
          };
        }
        const latency = 260 + Math.floor(Math.random() * 280);
        prov.status = 'healthy';
        prov.statusLabel = '正常';
        prov.latencyMs = latency;
        return {
          id: prov.id,
          ok: true,
          latencyMs: latency,
          status: 'healthy',
          message: `${prov.name} 连接正常（${latency} ms）`,
        };
      },
    );
  }

  updateFailoverOrder(orderedProviderIds: string[]): Promise<CloudProvider[]> {
    return this.call(
      'update_failover_order',
      { orderedProviderIds },
      () =>
        this.invokeHttp<CloudProvider[]>('/api/providers/failover', {
          method: 'PUT',
          body: JSON.stringify({ orderedProviderIds }),
        }),
      () => {
        for (const p of demoStore.providers) {
          const rank = orderedProviderIds.indexOf(p.id);
          p.failoverPriority = rank >= 0 ? rank + 1 : null;
        }
        demoStore.providers.sort((a, b) => {
          const ra = a.failoverPriority ?? 999;
          const rb = b.failoverPriority ?? 999;
          return ra - rb;
        });
        return structuredClone(demoStore.providers);
      },
    );
  }

  // ---- Glossary ----
  listGlossary(): Promise<ListGlossaryResponse> {
    return this.call(
      'list_glossary',
      undefined,
      () => this.invokeHttp<ListGlossaryResponse>('/api/glossary'),
      () => ({
        terms: structuredClone(demoStore.glossaryTerms),
        suggestions: structuredClone(demoStore.glossarySuggestions),
      }),
    );
  }

  upsertGlossaryTerm(request: UpsertGlossaryTermRequest): Promise<GlossaryTerm> {
    return this.call(
      'upsert_glossary_term',
      { request },
      () =>
        this.invokeHttp<GlossaryTerm>('/api/glossary', {
          method: 'POST',
          body: JSON.stringify(request),
        }),
      () => {
        const existing = request.id
          ? demoStore.glossaryTerms.find((t) => t.id === request.id)
          : demoStore.glossaryTerms.find(
              (t) => t.source.toLowerCase() === request.source.trim().toLowerCase() && t.scope === request.scope,
            );
        const scopeLabel = request.scope === 'global' ? '全局' : request.scope === 'proj-lightning' ? '本项目' : request.scope;
        if (existing) {
          existing.source = request.source.trim();
          existing.target = request.target.trim();
          existing.scope = request.scope;
          existing.scopeLabel = scopeLabel;
          existing.doNotTranslate = request.doNotTranslate;
          return structuredClone(existing);
        }
        const term: GlossaryTerm = {
          id: `term-${Date.now()}-${Math.floor(Math.random() * 1000)}`,
          source: request.source.trim(),
          target: request.target.trim(),
          scope: request.scope,
          scopeLabel,
          origin: request.origin ?? 'manual',
          doNotTranslate: request.doNotTranslate,
        };
        demoStore.glossaryTerms.unshift(term);
        return structuredClone(term);
      },
    );
  }

  deleteGlossaryTerm(termId: string): Promise<void> {
    return this.call(
      'delete_glossary_term',
      { termId },
      () => this.invokeHttp<void>(`/api/glossary/${encodeURIComponent(termId)}`, { method: 'DELETE' }),
      () => {
        demoStore.glossaryTerms = demoStore.glossaryTerms.filter((t) => t.id !== termId);
      },
    );
  }

  importGlossaryCsv(csvContent: string, scope = 'global'): Promise<GlossaryTerm[]> {
    return this.call(
      'import_glossary_csv',
      { csvContent, scope },
      () =>
        this.invokeHttp<GlossaryTerm[]>('/api/glossary/import', {
          method: 'POST',
          body: JSON.stringify({ csvContent, scope }),
        }),
      () => {
        const lines = csvContent
          .split(/\r?\n/)
          .map((l) => l.trim())
          .filter(Boolean);
        const added: GlossaryTerm[] = [];
        for (const line of lines) {
          const [rawSource, rawTarget] = line.split(',').map((s) => s?.trim().replace(/^"|"$/g, ''));
          if (!rawSource || !rawTarget || rawSource.toLowerCase() === 'source') continue;
          const term: GlossaryTerm = {
            id: `term-csv-${Date.now()}-${added.length}`,
            source: rawSource,
            target: rawTarget,
            scope,
            scopeLabel: scope === 'global' ? '全局' : scope,
            origin: 'manual',
          };
          demoStore.glossaryTerms.unshift(term);
          added.push(structuredClone(term));
        }
        return added;
      },
    );
  }

  dismissGlossarySuggestion(suggestionId: string) {
    demoStore.glossarySuggestions = demoStore.glossarySuggestions.filter((s) => s.id !== suggestionId);
  }

  // ---- Settings & OS Integration ----
  getSettings(): Promise<AppSettings> {
    return this.call(
      'get_settings',
      undefined,
      () => this.invokeHttp<AppSettings>('/api/settings'),
      () => structuredClone(demoStore.settings),
    );
  }

  updateSettings(patch: Partial<AppSettings>): Promise<AppSettings> {
    return this.call(
      'update_settings',
      { patch },
      () =>
        this.invokeHttp<AppSettings>('/api/settings', {
          method: 'PATCH',
          body: JSON.stringify(patch),
        }),
      () => demoStore.saveSettings(patch),
    );
  }

  pickMediaFiles(directory = false): Promise<PickMediaFilesResponse> {
    return this.call(
      'pick_media_files',
      { directory },
      null,
      () => ({
        paths: directory
          ? ['D:\\Videos\\Batch\\EP01_Intro.mkv', 'D:\\Videos\\Batch\\EP02_DeepDive.mkv']
          : ['D:\\Videos\\Cosmos_Episode_04_4K.mkv'],
      }),
    );
  }

  pickExecutableFile(): Promise<PickPathResponse> {
    return this.call(
      'pick_executable_file',
      undefined,
      null,
      () => ({ path: 'D:\\ai\\bin\\whisper-cli.exe' }),
    );
  }

  pickDirectory(): Promise<PickPathResponse> {
    return this.call(
      'pick_directory',
      undefined,
      null,
      () => ({ path: 'D:\\ai\\models' }),
    );
  }

  openInPlayer(mediaPath: string, subtitlePath?: string | null, player: 'mpv' | 'potplayer' | 'system' = 'system'): Promise<{ ok: boolean; message: string }> {
    return this.call(
      'open_in_player',
      { mediaPath, subtitlePath, player },
      null,
      () => ({
        ok: true,
        message: `已唤起 ${player === 'system' ? '默认播放器' : player} 打开 ${mediaPath.split(/[/\\]/).pop()}`,
      }),
    );
  }

  exportDiagnostics(): Promise<ExportDiagnosticsResponse> {
    return this.call(
      'export_diagnostics',
      undefined,
      () => this.invokeHttp<ExportDiagnosticsResponse>('/api/diagnostics', { method: 'POST' }),
      () => ({
        archivePath: 'C:\\Users\\Lin\\Desktop\\subforge-diagnostics-20261211.zip',
        sizeKb: 184,
        message: '已导出脱敏诊断包（不含 API 密钥与音频内容）',
      }),
    );
  }
}

export const bridge = new SubForgeBridge();
