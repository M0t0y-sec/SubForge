import { useMemo, useState } from 'react';
import {
  AlertCircle,
  Captions,
  Check,
  ChevronDown,
  ChevronUp,
  Cpu,
  Download,
  Loader2,
  Pause,
  Play,
  Plus,
  RotateCcw,
  ShieldCheck,
  Trash2,
  XCircle,
} from 'lucide-react';
import { useAppStore } from '../store/useAppStore';
import { formatDuration, formatEta, formatShortTime, langLabel } from '../lib/format';

type FilterTab = 'all' | 'active' | 'done';

export function TasksView() {
  const projects = useAppStore((s) => s.projects);
  const selectedJobId = useAppStore((s) => s.selectedJobId);
  const jobDetail = useAppStore((s) => s.jobDetail);
  const livePreviewByJob = useAppStore((s) => s.livePreviewByJob);
  const selectJob = useAppStore((s) => s.selectJob);
  const pauseJob = useAppStore((s) => s.pauseJob);
  const resumeJob = useAppStore((s) => s.resumeJob);
  const cancelJob = useAppStore((s) => s.cancelJob);
  const deleteJob = useAppStore((s) => s.deleteJob);
  const clearFinishedJobs = useAppStore((s) => s.clearFinishedJobs);
  const retryJob = useAppStore((s) => s.retryJob);
  const pauseAllRunning = useAppStore((s) => s.pauseAllRunning);
  const openProjectInEditor = useAppStore((s) => s.openProjectInEditor);
  const triggerNewTaskFocus = useAppStore((s) => s.triggerNewTaskFocus);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const installWhisperCli = useAppStore((s) => s.installWhisperCli);
  const whisperCliInstalling = useAppStore((s) => s.whisperCliInstalling);
  const whisperCliInstallProgress = useAppStore((s) => s.whisperCliInstallProgress);

  const [filter, setFilter] = useState<FilterTab>('all');
  const [recoveryExpanded, setRecoveryExpanded] = useState(false);

  const counts = useMemo(
    () => ({
      all: projects.length,
      active: projects.filter((p) => p.status === 'running' || p.status === 'queued').length,
      done: projects.filter((p) => p.status === 'completed').length,
      finished: projects.filter(
        (p) => p.status === 'completed' || p.status === 'failed' || p.status === 'cancelled',
      ).length,
    }),
    [projects],
  );

  const filtered = useMemo(() => {
    if (filter === 'active') {
      return projects.filter((p) => p.status === 'running' || p.status === 'queued');
    }
    if (filter === 'done') {
      return projects.filter((p) => p.status === 'completed');
    }
    return projects;
  }, [projects, filter]);

  const activeProject = jobDetail?.project ?? projects[0] ?? null;
  const activeError = jobDetail?.error || activeProject?.error || null;
  const isWhisperCliMissingError = Boolean(
    activeError && /whisper[-_]?cli|whisper\.cpp|whisper\.exe/i.test(activeError),
  );
  const liveItems = activeProject ? livePreviewByJob[activeProject.id] ?? jobDetail?.livePreview ?? [] : [];

  return (
    <div className="h-full grid grid-cols-[360px_1fr] min-h-0">
      {/* Left Master List */}
      <div className="border-r flex flex-col min-h-0" style={{ borderColor: 'var(--bd)' }}>
        <div className="px-4 pt-4 pb-3 flex items-center gap-2">
          <div className="sf-seg">
            <button
              type="button"
              className={filter === 'all' ? 'active' : ''}
              onClick={() => setFilter('all')}
            >
              全部 {counts.all}
            </button>
            <button
              type="button"
              className={filter === 'active' ? 'active' : ''}
              onClick={() => setFilter('active')}
            >
              进行中 {counts.active}
            </button>
            <button
              type="button"
              className={filter === 'done' ? 'active' : ''}
              onClick={() => setFilter('done')}
            >
              已完成
            </button>
          </div>
          <div className="ml-auto flex items-center gap-1">
            {counts.finished > 0 && (
              <button
                type="button"
                className="sf-ib hover:!text-[var(--er)]"
                title={`清理已结束任务 (${counts.finished})`}
                aria-label="清理已结束任务"
                onClick={() => void clearFinishedJobs()}
              >
                <Trash2 size={15} />
              </button>
            )}
            <button
              type="button"
              className="sf-ib"
              title="全部暂停"
              aria-label="全部暂停"
              onClick={() => void pauseAllRunning()}
            >
              <Pause size={15} />
            </button>
          </div>
        </div>

        <div className="flex-1 overflow-y-auto px-3 pb-3 flex flex-col gap-2">
          {filtered.length === 0 ? (
            <div className="py-12 px-4 text-center">
              <div className="font-medium mb-1">当前筛选下没有任务</div>
              <p className="text-[12px] mb-4" style={{ color: 'var(--mu)' }}>
                拖入任意视频或音频文件，即可开始全自动流水线处理。
              </p>
              <button type="button" className="sf-btn sf-btn-primary" onClick={triggerNewTaskFocus}>
                新建翻译任务
              </button>
            </div>
          ) : (
            filtered.map((job) => {
              const selected = job.id === (selectedJobId ?? activeProject?.id);
              const isDone = job.status === 'completed';
              const isRun = job.status === 'running';
              const isPaused = job.status === 'paused';
              const isFailed = job.status === 'failed';
              const isCancelled = job.status === 'cancelled';

              return (
                <div
                  key={job.id}
                  role="button"
                  tabIndex={0}
                  onClick={() => void selectJob(job.id)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' || e.key === ' ') {
                      e.preventDefault();
                      void selectJob(job.id);
                    }
                  }}
                  className="group w-full text-left rounded-xl p-3.5 border transition-colors cursor-pointer"
                  style={{
                    background: selected ? 'var(--s2)' : 'transparent',
                    borderColor: selected ? 'var(--bd2)' : 'transparent',
                  }}
                >
                  <div className="flex items-center gap-1.5">
                    <span className="font-medium truncate">{job.name}</span>
                    {isRun ? (
                      <Loader2 size={14} className="ml-auto flex-none animate-spin" style={{ color: 'var(--ac2)' }} />
                    ) : isDone ? (
                      <Check size={15} className="ml-auto flex-none" style={{ color: 'var(--ok)' }} />
                    ) : isFailed ? (
                      <span className="ml-auto sf-tag sf-tag-er">
                        <AlertCircle size={11} />
                        失败
                      </span>
                    ) : isPaused ? (
                      <span className="ml-auto sf-tag sf-tag-wa">已暂停</span>
                    ) : isCancelled ? (
                      <span className="ml-auto sf-tag sf-tag-mu">已取消</span>
                    ) : (
                      <span className="ml-auto sf-tag sf-tag-mu">排队</span>
                    )}
                    <button
                      type="button"
                      className={`sf-ib w-6 h-6 flex-none hover:!text-[var(--er)] transition-opacity ${
                        selected || isFailed
                          ? 'opacity-65 hover:opacity-100'
                          : 'opacity-0 group-hover:opacity-100 focus:opacity-100'
                      }`}
                      title="删除任务"
                      aria-label={`删除任务 ${job.name}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        void deleteJob(job.id);
                      }}
                    >
                      <Trash2 size={13} />
                    </button>
                  </div>

                  <div className="text-[12px] mt-0.5 sf-mono" style={{ color: 'var(--mu)' }}>
                    {formatDuration(job.durationSec)} · {langLabel(job.sourceLang)} → {langLabel(job.targetLang)}
                  </div>

                  {/* 5-Stage Segmented Progress Bar */}
                  <div className="flex gap-1 mt-3" aria-label="5 阶段进度条">
                    {job.stages.map((pct, sIdx) => (
                      <div key={sIdx} className="sf-bar flex-1">
                        <i
                          style={{
                            width: `${isFailed && pct === 0 && sIdx === 0 ? 100 : pct}%`,
                            background: isDone
                              ? 'var(--ok)'
                              : isFailed
                                ? 'var(--er)'
                                : isPaused
                                  ? 'var(--wa)'
                                  : 'var(--ac)',
                          }}
                        />
                      </div>
                    ))}
                  </div>

                  <div
                    className="text-[11.5px] mt-2 truncate"
                    style={{ color: isFailed ? 'var(--er)' : 'var(--mu)' }}
                    title={isFailed && job.error ? job.error : undefined}
                  >
                    {isDone
                      ? `已完成 · 费用 ¥${job.costRmb.toFixed(2)}`
                      : isFailed
                        ? `处理失败 · ${job.error || '点击查看详细原因'}`
                        : isRun
                          ? `${job.speedMultiplier}× 实时 · ${formatEta(job.etaSec)}`
                          : isPaused
                            ? `已暂停 · 进度 ${job.progress}%（断点已保存）`
                            : isCancelled
                              ? '任务已取消'
                              : '排队中 · 等待显存释放'}
                  </div>
                </div>
              );
            })
          )}
        </div>
      </div>

      {/* Right Detail Pane */}
      <div className="overflow-y-auto min-w-0">
        {!activeProject || !jobDetail ? (
          <div className="h-full grid place-items-center p-10 text-center">
            <div className="max-w-[320px]">
              <div className="text-[16px] font-semibold">暂无任务</div>
              <p className="mt-1.5 text-[13px] leading-relaxed" style={{ color: 'var(--mu)' }}>
                拖入视频或音频文件即可启动全自动字幕流水线，随时可查看实时进度与字幕预览。
              </p>
              <button
                type="button"
                className="sf-btn sf-btn-primary mt-5"
                onClick={triggerNewTaskFocus}
              >
                <Plus size={15} />
                新建任务
              </button>
            </div>
          </div>
        ) : (
          <div className="px-8 pt-6 pb-10 max-w-[980px]">
            {/* Header */}
            <div className="flex items-start gap-4">
              <div
                className="sf-thumb w-[120px] flex-none"
                style={{ background: activeProject.thumbnailGradient }}
              />
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <h2 className="text-[18px] font-semibold tracking-[-0.01em] truncate">
                    {activeProject.name}
                  </h2>
                  {activeProject.status === 'running' && (
                    <span className="sf-tag sf-tag-ac">
                      <span
                        className="w-1.5 h-1.5 rounded-full sf-pulse"
                        style={{ background: 'var(--ac2)' }}
                      />
                      处理中
                    </span>
                  )}
                  {activeProject.status === 'completed' && (
                    <span className="sf-tag sf-tag-ok">已完成</span>
                  )}
                  {activeProject.status === 'failed' && (
                    <span className="sf-tag sf-tag-er">
                      <AlertCircle size={11} />
                      失败
                    </span>
                  )}
                  {activeProject.status === 'paused' && (
                    <span className="sf-tag sf-tag-wa">已暂停</span>
                  )}
                  {activeProject.status === 'cancelled' && (
                    <span className="sf-tag sf-tag-mu">已取消</span>
                  )}
                  {activeProject.status === 'queued' && (
                    <span className="sf-tag sf-tag-mu">排队中</span>
                  )}
                </div>

                <div className="mt-1 text-[13px]" style={{ color: 'var(--mu)' }}>
                  <span className="sf-mono">{formatDuration(activeProject.durationSec)}</span> ·{' '}
                  {langLabel(activeProject.sourceLang)} → {langLabel(activeProject.targetLang)} ·{' '}
                  {activeProject.asrEngine} + {activeProject.translatorEngine} ·{' '}
                  {activeProject.translationMode === 'polish'
                    ? '精修模式'
                    : activeProject.translationMode === 'fast'
                      ? '快速模式'
                      : '标准模式'}
                </div>

                <div className="flex flex-wrap gap-2 mt-3">
                  {activeProject.status === 'running' ? (
                    <button
                      type="button"
                      className="sf-btn sf-btn-ghost h-8"
                      onClick={() => void pauseJob(activeProject.id)}
                    >
                      <Pause size={14} />
                      暂停
                    </button>
                  ) : activeProject.status === 'paused' || activeProject.status === 'queued' ? (
                    <button
                      type="button"
                      className="sf-btn sf-btn-ghost h-8"
                      onClick={() => void resumeJob(activeProject.id)}
                    >
                      <Play size={14} />
                      恢复处理
                    </button>
                  ) : activeProject.status === 'failed' || activeProject.status === 'cancelled' ? (
                    <button
                      type="button"
                      className="sf-btn sf-btn-primary h-8"
                      onClick={() => void retryJob(activeProject)}
                    >
                      <RotateCcw size={14} />
                      重试任务
                    </button>
                  ) : null}

                  {activeProject.status !== 'failed' && (
                    <button
                      type="button"
                      className="sf-btn sf-btn-primary h-8"
                      onClick={() => void openProjectInEditor(activeProject.id)}
                    >
                      <Captions size={14} />
                      {activeProject.status === 'completed' ? '打开字幕编辑器' : '边处理边编辑'}
                    </button>
                  )}

                  {activeProject.status !== 'completed' &&
                    activeProject.status !== 'cancelled' &&
                    activeProject.status !== 'failed' && (
                      <button
                        type="button"
                        className="sf-btn sf-btn-quiet h-8"
                        onClick={() => void cancelJob(activeProject.id)}
                      >
                        <XCircle size={14} />
                        取消
                      </button>
                    )}

                  <button
                    type="button"
                    className="sf-btn sf-btn-ghost h-8 hover:!text-[var(--er)] hover:!border-[var(--er)]"
                    onClick={() => void deleteJob(activeProject.id)}
                  >
                    <Trash2 size={14} />
                    删除
                  </button>
                </div>
              </div>

              <div className="ml-auto text-right flex-none">
                <div
                  className="text-[28px] font-semibold tracking-tight sf-mono"
                  style={{ color: activeProject.status === 'failed' ? 'var(--er)' : 'var(--tx)' }}
                >
                  {activeProject.status === 'failed' ? '失败' : `${activeProject.progress}%`}
                </div>
                <div
                  className="text-[12px] sf-mono"
                  style={{ color: activeProject.status === 'failed' ? 'var(--er)' : 'var(--mu)' }}
                >
                  {activeProject.status === 'completed'
                    ? '全部阶段已完成'
                    : activeProject.status === 'failed'
                      ? '处理失败 · 请查看下方原因'
                      : activeProject.status === 'cancelled'
                        ? '任务已取消'
                        : activeProject.status === 'paused'
                          ? '已暂停 · 断点已保存'
                          : `${formatEta(activeProject.etaSec)} · ${activeProject.speedMultiplier}× 实时`}
                </div>
              </div>
            </div>

            {/* Actionable Error Callout Banner */}
            {activeProject.status === 'failed' && (
              <div
                className="rounded-xl p-4 mt-5 border flex items-start gap-3 sf-fade-in"
                style={{
                  background: 'var(--ers)',
                  borderColor: 'color-mix(in srgb, var(--er) 35%, transparent)',
                }}
                role="alert"
              >
                <AlertCircle size={18} style={{ color: 'var(--er)' }} className="mt-0.5 flex-none" />
                <div className="min-w-0 flex-1">
                  <div className="font-semibold text-[13.5px]" style={{ color: 'var(--er)' }}>
                    任务执行失败
                  </div>
                  <div className="text-[12.5px] mt-1 leading-relaxed break-words">
                    {activeError || '处理流水线发生异常，请检查模型与引擎配置后重试。'}
                  </div>

                  <div className="flex flex-wrap items-center gap-2 mt-3">
                    {isWhisperCliMissingError && (
                      <button
                        type="button"
                        className="sf-btn sf-btn-primary h-8 text-[12.5px]"
                        disabled={whisperCliInstalling}
                        onClick={async () => {
                          const res = await installWhisperCli();
                          if (res.valid) {
                            await retryJob(activeProject);
                          }
                        }}
                      >
                        {whisperCliInstalling ? (
                          <>
                            <Loader2 size={13} className="animate-spin" />
                            下载安装中 {whisperCliInstallProgress}%…
                          </>
                        ) : (
                          <>
                            <Download size={13} />
                            一键下载安装 whisper-cli
                          </>
                        )}
                      </button>
                    )}

                    <button
                      type="button"
                      className="sf-btn sf-btn-ghost h-8 text-[12.5px]"
                      onClick={() => setActiveView('models')}
                    >
                      <Cpu size={13} />
                      前往模型与服务
                    </button>

                    <button
                      type="button"
                      className="sf-btn sf-btn-ghost h-8 text-[12.5px]"
                      onClick={() => void retryJob(activeProject)}
                    >
                      <RotateCcw size={13} />
                      重试任务
                    </button>
                  </div>
                </div>
              </div>
            )}

            {/* 5-Stage Pipeline Node Graph */}
            <div className="sf-card p-5 mt-6">
              <div className="flex items-start">
                {jobDetail.stages.map((stage, i) => {
                  const done = stage.progress >= 100;
                  const failed = stage.status === 'failed';
                  const running = !failed && stage.progress > 0 && stage.progress < 100;
                  const nextProgress = jobDetail.stages[i + 1]?.progress ?? 0;
                  const lineWidth = Math.min(100, nextProgress > 0 ? 100 : done ? 50 : 0);

                  return (
                    <div key={stage.key} className="contents">
                      <div className="flex flex-col items-center w-[112px] flex-none text-center">
                        <div
                          className="w-8 h-8 rounded-full grid place-items-center transition-all"
                          style={
                            failed
                              ? {
                                  background: 'var(--ers)',
                                  color: 'var(--er)',
                                  boxShadow: '0 0 0 4px var(--ers)',
                                }
                              : done
                                ? { background: 'var(--ac)', color: '#fff' }
                                : running
                                  ? {
                                      background: 'var(--acs)',
                                      color: 'var(--ac2)',
                                      boxShadow: '0 0 0 4px var(--acs)',
                                    }
                                  : {
                                      background: 'var(--s2)',
                                      color: 'var(--fa)',
                                      border: '1px solid var(--bd)',
                                    }
                          }
                        >
                          {failed ? (
                            <AlertCircle size={15} />
                          ) : done ? (
                            <Check size={15} />
                          ) : running ? (
                            <span className="text-[11px] font-semibold sf-mono">{stage.progress}</span>
                          ) : (
                            <span className="text-[12px] sf-mono">{i + 1}</span>
                          )}
                        </div>
                        <div
                          className="mt-2 font-medium text-[12.5px]"
                          style={{
                            color: failed ? 'var(--er)' : !done && !running ? 'var(--mu)' : 'var(--tx)',
                          }}
                        >
                          {stage.label}
                        </div>
                        <div
                          className="text-[11px] mt-0.5 leading-snug line-clamp-2 max-w-[112px] break-words"
                          style={{ color: failed ? 'var(--er)' : 'var(--mu)' }}
                          title={stage.detail}
                        >
                          {failed && stage.detail.length > 24 ? '执行失败' : stage.detail}
                        </div>
                      </div>

                      {i < jobDetail.stages.length - 1 && (
                        <div
                          className="flex-1 h-[2px] mt-[15px] rounded-full overflow-hidden"
                          style={{ background: 'var(--s3)' }}
                        >
                          <div
                            className="h-full transition-all duration-500"
                            style={{ width: `${lineWidth}%`, background: 'var(--ac)' }}
                          />
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            </div>

            {/* 4 Real-Time Telemetry Cards */}
            <div className="grid grid-cols-4 gap-3 mt-3">
              <div className="sf-card p-4">
                <div className="text-[12px]" style={{ color: 'var(--mu)' }}>GPU 利用率</div>
                <div className="text-[20px] font-semibold sf-mono mt-1">
                  {jobDetail.telemetry.gpuUtilizationPct}%
                </div>
                <div className="sf-bar mt-2">
                  <i style={{ width: `${jobDetail.telemetry.gpuUtilizationPct}%` }} />
                </div>
              </div>

              <div className="sf-card p-4">
                <div className="text-[12px]" style={{ color: 'var(--mu)' }}>显存占用</div>
                <div className="text-[20px] font-semibold sf-mono mt-1">
                  {jobDetail.telemetry.vramUsedGb.toFixed(1)}
                  <span className="text-[13px] font-normal" style={{ color: 'var(--mu)' }}>
                    {' '}
                    / {jobDetail.telemetry.vramTotalGb} GB
                  </span>
                </div>
                <div className="sf-bar mt-2">
                  <i
                    style={{
                      width: `${Math.min(100, (jobDetail.telemetry.vramUsedGb / Math.max(1, jobDetail.telemetry.vramTotalGb)) * 100)}%`,
                    }}
                  />
                </div>
              </div>

              <div className="sf-card p-4">
                <div className="text-[12px]" style={{ color: 'var(--mu)' }}>API 并发（自适应）</div>
                <div className="text-[20px] font-semibold sf-mono mt-1">
                  {jobDetail.telemetry.apiConcurrency}
                  <span className="text-[13px] font-normal" style={{ color: 'var(--mu)' }}>
                    {' '}
                    / {jobDetail.telemetry.apiMaxConcurrency}
                  </span>
                </div>
                <div className="sf-bar mt-2">
                  <i
                    style={{
                      width: `${Math.min(100, (jobDetail.telemetry.apiConcurrency / Math.max(1, jobDetail.telemetry.apiMaxConcurrency)) * 100)}%`,
                      background: 'var(--ok)',
                    }}
                  />
                </div>
              </div>

              <div className="sf-card p-4">
                <div className="text-[12px]" style={{ color: 'var(--mu)' }}>本次花费</div>
                <div className="text-[20px] font-semibold sf-mono mt-1">
                  ¥{activeProject.costRmb.toFixed(2)}
                </div>
                <div className="text-[11.5px] mt-1.5 sf-mono" style={{ color: 'var(--mu)' }}>
                  预计 ¥{activeProject.estimatedCostRmb.toFixed(2)} · 缓存命中 {activeProject.cacheHitPct}%
                </div>
              </div>
            </div>

            {/* Live Streaming Subtitle Preview */}
            <div className="sf-card mt-3 overflow-hidden">
              <div
                className="flex items-center px-5 h-12 border-b"
                style={{ borderColor: 'var(--bd)' }}
              >
                <span className="font-semibold">实时预览</span>
                <span className="ml-2 sf-mono text-[12px]" style={{ color: 'var(--mu)' }}>
                  已生成 {activeProject.completedSegments} / {activeProject.segmentCount} 条
                </span>
                <span className="ml-auto flex items-center gap-1.5 text-[12px]" style={{ color: 'var(--mu)' }}>
                  <span
                    className={`w-1.5 h-1.5 rounded-full ${activeProject.status === 'running' ? 'sf-pulse' : ''}`}
                    style={{ background: activeProject.status === 'running' ? 'var(--ok)' : 'var(--fa)' }}
                  />
                  {activeProject.status === 'running' ? '流式输出中' : '最新已生成字幕'}
                </span>
              </div>

              <div className="min-h-[280px] divide-y" style={{ borderColor: 'var(--bd)' }}>
                {liveItems.slice(0, 6).map((item) => (
                  <div
                    key={item.id}
                    className="sf-fade-in grid grid-cols-[86px_1fr] gap-4 px-5 py-3"
                  >
                    <div className="sf-mono text-[11.5px] pt-0.5" style={{ color: 'var(--fa)' }}>
                      {formatShortTime(item.startSec, 0)}
                    </div>
                    <div className="min-w-0">
                      <div className="text-[12.5px]" style={{ color: 'var(--mu)' }}>
                        {item.sourceText}
                      </div>
                      <div className="mt-0.5 text-[14px]">{item.targetText}</div>
                    </div>
                  </div>
                ))}
              </div>
            </div>

            {/* Subtle Auto-Recovery Log Strip */}
            <div className="mt-3 px-1">
              <button
                type="button"
                onClick={() => setRecoveryExpanded((v) => !v)}
                className="w-full flex items-center gap-2 text-[12px] text-left cursor-pointer py-1"
                style={{ color: 'var(--mu)' }}
              >
                <ShieldCheck size={14} style={{ color: 'var(--ac2)' }} className="flex-none" />
                <span className="truncate">{jobDetail.summaryLine}</span>
                <span className="ml-auto flex-none" style={{ color: 'var(--fa)' }}>
                  {recoveryExpanded ? <ChevronUp size={14} /> : <ChevronDown size={14} />}
                </span>
              </button>

              {recoveryExpanded && (
                <div
                  className="sf-card mt-2 p-3 flex flex-col gap-2 text-[12px]"
                  style={{ background: 'var(--s2)' }}
                >
                  {jobDetail.recoveryLogs.map((log) => (
                    <div key={log.id} className="flex items-start gap-2.5">
                      <span className="sf-mono flex-none" style={{ color: 'var(--fa)' }}>
                        {log.timestamp}
                      </span>
                      <span style={{ color: 'var(--tx)' }}>{log.message}</span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
