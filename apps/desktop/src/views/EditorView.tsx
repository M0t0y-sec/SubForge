import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import {
  AlertTriangle,
  Check,
  ChevronDown,
  Download,
  Film,
  Merge,
  Pause,
  Play,
  Redo2,
  RefreshCw,
  Scissors,
  Search,
  SkipBack,
  SkipForward,
  Undo2,
  X,
} from 'lucide-react';
import { useAppStore } from '../store/useAppStore';
import { WaveformTimeline } from '../components/WaveformTimeline';
import { AnchoredPopover } from '../components/AnchoredPopover';
import { formatShortTime, formatSrtTime } from '../lib/format';
import type { EditorViewMode, SubtitleFormat, SubtitleSegment } from '../types/subforge';

const EXPORT_FORMATS: Array<{ format: SubtitleFormat; label: string; desc: string }> = [
  { format: 'srt', label: 'SRT 字幕 (.srt)', desc: '最通用，mpv / PotPlayer / VLC 自动加载' },
  { format: 'ass', label: 'ASS 样式字幕 (.ass)', desc: '精美双语排版与自定义字体阴影' },
  { format: 'vtt', label: 'WebVTT (.vtt)', desc: '网页播放器与 HTML5 视频' },
  { format: 'lrc', label: 'LRC 歌词 (.lrc)', desc: '音频与播客时间轴' },
  { format: 'txt', label: '纯文本讲稿 (.txt)', desc: '导出为无时间码文字稿' },
  { format: 'mkv_soft', label: '软字幕封装进 MKV', desc: '无损不重编码，几秒完成' },
  { format: 'mp4_hard', label: '硬字幕烧录 MP4', desc: 'NVENC 硬件加速压制' },
];

const RATES = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

export function EditorView() {
  const activeEditorProjectId = useAppStore((s) => s.activeEditorProjectId);
  const projects = useAppStore((s) => s.projects);
  const durationSec = useAppStore((s) => s.editorDurationSec);
  const waveformPeaks = useAppStore((s) => s.editorWaveformPeaks);
  const segments = useAppStore((s) => s.editorSegments);
  const undoCount = useAppStore((s) => s.editorUndoStack.length);
  const redoCount = useAppStore((s) => s.editorRedoStack.length);
  const saveState = useAppStore((s) => s.editorSaveState);
  const resolvedTheme = useAppStore((s) => s.resolvedTheme);

  const updateSegmentLocal = useAppStore((s) => s.updateSegmentLocal);
  const retranslateSegment = useAppStore((s) => s.retranslateSegment);
  const splitSegment = useAppStore((s) => s.splitSegment);
  const mergeWithNextSegment = useAppStore((s) => s.mergeWithNextSegment);
  const bulkReplaceInSegments = useAppStore((s) => s.bulkReplaceInSegments);
  const undoEditor = useAppStore((s) => s.undoEditor);
  const redoEditor = useAppStore((s) => s.redoEditor);
  const exportCurrentSubtitles = useAppStore((s) => s.exportCurrentSubtitles);
  const showToast = useAppStore((s) => s.showToast);

  const [viewMode, setViewMode] = useState<EditorViewMode>('bilingual');
  const [qaOnly, setQaOnly] = useState(false);
  const [qaPopoverOpen, setQaPopoverOpen] = useState(false);
  const [exportMenuOpen, setExportMenuOpen] = useState(false);
  const [findModalOpen, setFindModalOpen] = useState(false);
  const [findQuery, setFindQuery] = useState('');
  const [replaceQuery, setReplaceQuery] = useState('');
  const [useRegex, setUseRegex] = useState(false);
  const [replaceField, setReplaceField] = useState<'target' | 'source' | 'both'>('target');

  const [currentTime, setCurrentTime] = useState(0.9);
  const [playing, setPlaying] = useState(false);
  const [playbackRate, setPlaybackRate] = useState(1.0);
  const [selectedSegId, setSelectedSegId] = useState<string | null>(null);
  const [boltFlash, setBoltFlash] = useState(false);
  const [localVideoUrl, setLocalVideoUrl] = useState<string | null>(null);

  const videoRef = useRef<HTMLVideoElement>(null);
  const listParentRef = useRef<HTMLDivElement>(null);
  const fileVideoInputRef = useRef<HTMLInputElement>(null);
  const qaBtnRef = useRef<HTMLButtonElement>(null);
  const exportBtnRef = useRef<HTMLButtonElement>(null);
  const rafRef = useRef<number | null>(null);
  const lastFrameRef = useRef<number>(0);

  const activeProject = useMemo(
    () => projects.find((p) => p.id === activeEditorProjectId) ?? projects[0],
    [projects, activeEditorProjectId],
  );

  const qaSegments = useMemo(() => segments.filter((s) => s.qaFlags.length > 0), [segments]);
  const displayedSegments = useMemo(
    () => (qaOnly ? qaSegments : segments),
    [qaOnly, qaSegments, segments],
  );

  const avgCps = useMemo(() => {
    if (segments.length === 0) return '0.0';
    const sum = segments.reduce((acc, s) => acc + s.cps, 0);
    return (sum / segments.length).toFixed(1);
  }, [segments]);

  const currentSegment = useMemo(
    () => segments.find((s) => currentTime >= s.startSec && currentTime <= s.endSec) ?? null,
    [segments, currentTime],
  );

  const activeSegmentId = currentSegment?.id ?? selectedSegId ?? segments[0]?.id ?? null;
  const activeSegment = useMemo(
    () => segments.find((s) => s.id === activeSegmentId) ?? null,
    [segments, activeSegmentId],
  );

  // Trigger atmospheric lightning flash on segments 11 & 12 (matching prototype.html!)
  const prevIndexRef = useRef<number>(-1);
  useEffect(() => {
    const idx = currentSegment?.index ?? -1;
    if (idx !== prevIndexRef.current) {
      prevIndexRef.current = idx;
      if (idx === 11 || idx === 12) {
        setBoltFlash(true);
        const t = window.setTimeout(() => setBoltFlash(false), 550);
        return () => window.clearTimeout(t);
      }
    }
  }, [currentSegment?.index]);

  // Playback loop (real <video> or simulated preview)
  useEffect(() => {
    if (!playing) {
      if (videoRef.current && !videoRef.current.paused) {
        videoRef.current.pause();
      }
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
      return;
    }

    if (localVideoUrl && videoRef.current) {
      videoRef.current.playbackRate = playbackRate;
      void videoRef.current.play();
      const sync = () => {
        if (videoRef.current) {
          setCurrentTime(videoRef.current.currentTime);
        }
        rafRef.current = window.requestAnimationFrame(sync);
      };
      rafRef.current = window.requestAnimationFrame(sync);
      return () => {
        if (rafRef.current !== null) window.cancelAnimationFrame(rafRef.current);
      };
    }

    lastFrameRef.current = performance.now();
    const tick = (now: number) => {
      const dt = ((now - lastFrameRef.current) / 1000) * playbackRate;
      lastFrameRef.current = now;
      setCurrentTime((prev) => {
        const next = prev + dt;
        if (next >= durationSec) {
          setPlaying(false);
          return durationSec;
        }
        return next;
      });
      rafRef.current = window.requestAnimationFrame(tick);
    };
    rafRef.current = window.requestAnimationFrame(tick);
    return () => {
      if (rafRef.current !== null) window.cancelAnimationFrame(rafRef.current);
    };
  }, [playing, playbackRate, durationSec, localVideoUrl]);

  const seekTo = useCallback(
    (sec: number) => {
      const clamped = Math.max(0, Math.min(durationSec, sec));
      setCurrentTime(clamped);
      if (videoRef.current) {
        videoRef.current.currentTime = clamped;
      }
    },
    [durationSec],
  );

  const togglePlay = useCallback(() => {
    setPlaying((p) => {
      if (!p && currentTime >= durationSec - 0.05) {
        seekTo(0);
      }
      return !p;
    });
  }, [currentTime, durationSec, seekTo]);

  const stepSegment = useCallback(
    (delta: number) => {
      if (displayedSegments.length === 0) return;
      const idx = displayedSegments.findIndex((s) => s.id === activeSegmentId);
      const nextIdx =
        idx < 0 ? 0 : Math.max(0, Math.min(displayedSegments.length - 1, idx + delta));
      const target = displayedSegments[nextIdx];
      setSelectedSegId(target.id);
      seekTo(target.startSec + 0.02);
    },
    [displayedSegments, activeSegmentId, seekTo],
  );

  // Virtualizer for 10,000+ subtitle rows
  const rowVirtualizer = useVirtualizer({
    count: displayedSegments.length,
    getScrollElement: () => listParentRef.current,
    estimateSize: () => (viewMode === 'bilingual' ? 92 : 68),
    overscan: 8,
  });

  // Auto-scroll active row into view when segment changes during playback
  useEffect(() => {
    if (!activeSegmentId) return;
    const idx = displayedSegments.findIndex((s) => s.id === activeSegmentId);
    if (idx >= 0) {
      rowVirtualizer.scrollToIndex(idx, { align: 'auto' });
    }
  }, [activeSegmentId, displayedSegments, rowVirtualizer]);

  // Editor keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const el = document.activeElement as HTMLElement | null;
      const inInput =
        el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.isContentEditable);

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
        e.preventDefault();
        setFindModalOpen(true);
        return;
      }

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z' && !inInput) {
        e.preventDefault();
        if (e.shiftKey) redoEditor();
        else undoEditor();
        return;
      }

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'y' && !inInput) {
        e.preventDefault();
        redoEditor();
        return;
      }

      if (inInput) return;

      if (e.code === 'Space') {
        e.preventDefault();
        togglePlay();
      } else if (e.key === 'ArrowDown') {
        e.preventDefault();
        stepSegment(1);
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        stepSegment(-1);
      } else if (e.key.toLowerCase() === 'r' && activeSegment) {
        e.preventDefault();
        void retranslateSegment(activeSegment.id, 'polish');
      } else if (e.key === '[' && activeSegment) {
        e.preventDefault();
        const nextStart = Math.max(0, Math.min(activeSegment.endSec - 0.4, activeSegment.startSec - 0.2));
        void updateSegmentLocal(activeSegment.id, { startSec: nextStart });
      } else if (e.key === ']' && activeSegment) {
        e.preventDefault();
        const nextEnd = Math.min(durationSec, Math.max(activeSegment.startSec + 0.4, activeSegment.endSec + 0.2));
        void updateSegmentLocal(activeSegment.id, { endSec: nextEnd });
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [
    togglePlay,
    stepSegment,
    activeSegment,
    retranslateSegment,
    updateSegmentLocal,
    durationSec,
    undoEditor,
    redoEditor,
  ]);

  const handleBulkReplace = async () => {
    try {
      const count = await bulkReplaceInSegments(findQuery, replaceQuery, useRegex, replaceField);
      showToast(count > 0 ? `已替换 ${count} 处匹配文本` : '没有找到匹配项', count > 0 ? 'ok' : 'wa');
      if (count > 0) setFindModalOpen(false);
    } catch {
      showToast('正则表达式语法有误，请检查后重试', 'er');
    }
  };

  return (
    <div className="h-full flex flex-col min-h-0">
      {/* Editor Top Bar */}
      <div
        className="h-12 flex-none flex items-center gap-3 px-5 border-b"
        style={{ borderColor: 'var(--bd)' }}
      >
        <div className="font-medium truncate max-w-[230px]">
          {(activeProject?.name ?? 'Lightning_Documentary_4K').replace(/\.[^.]+$/, '')}
        </div>
        <span className="text-[12px] flex items-center gap-1 flex-none" style={{ color: 'var(--mu)' }}>
          <Check size={13} style={{ color: 'var(--ok)' }} />
          {saveState === 'saving' ? '正在保存…' : '已自动保存'}
        </span>

        {/* View Mode Segmented Control */}
        <div className="sf-seg ml-2">
          <button
            type="button"
            className={viewMode === 'bilingual' ? 'active' : ''}
            onClick={() => setViewMode('bilingual')}
          >
            双语
          </button>
          <button
            type="button"
            className={viewMode === 'target' ? 'active' : ''}
            onClick={() => setViewMode('target')}
          >
            仅译文
          </button>
          <button
            type="button"
            className={viewMode === 'source' ? 'active' : ''}
            onClick={() => setViewMode('source')}
          >
            仅原文
          </button>
        </div>

        {/* Right Actions */}
        <div className="ml-auto flex items-center gap-1.5">
          <button
            type="button"
            className="sf-ib"
            title="撤销 (Ctrl+Z)"
            aria-label="撤销"
            disabled={undoCount === 0}
            style={{ opacity: undoCount === 0 ? 0.35 : 1 }}
            onClick={undoEditor}
          >
            <Undo2 size={15} />
          </button>
          <button
            type="button"
            className="sf-ib"
            title="重做 (Ctrl+Y)"
            aria-label="重做"
            disabled={redoCount === 0}
            style={{ opacity: redoCount === 0 ? 0.35 : 1 }}
            onClick={redoEditor}
          >
            <Redo2 size={15} />
          </button>

          <button
            type="button"
            className="sf-btn sf-btn-quiet h-8"
            onClick={() => setFindModalOpen(true)}
          >
            <Search size={14} />
            查找替换
          </button>

          <button
            type="button"
            className="sf-btn sf-btn-quiet h-8"
            disabled={!activeSegment}
            onClick={() => activeSegment && void retranslateSegment(activeSegment.id, 'polish')}
          >
            <RefreshCw size={14} />
            重译所选
          </button>

          {/* QA Popover */}
          <button
            ref={qaBtnRef}
            type="button"
            className="sf-tag sf-tag-wa h-7 px-2.5 cursor-pointer border-0"
            onClick={() => setQaPopoverOpen((v) => !v)}
          >
            <AlertTriangle size={13} />
            质检 {qaSegments.length} 项
          </button>
          <AnchoredPopover
            open={qaPopoverOpen}
            anchorRef={qaBtnRef}
            onClose={() => setQaPopoverOpen(false)}
            placement="bottom-end"
            width={300}
            className="p-2.5"
          >
            <div className="flex items-center justify-between px-1 pb-2 border-b" style={{ borderColor: 'var(--bd)' }}>
              <span className="font-medium text-[12.5px]">质检待复核 ({qaSegments.length})</span>
              <button
                type="button"
                className="text-[11.5px] cursor-pointer"
                style={{ color: 'var(--ac2)' }}
                onClick={() => setQaOnly((v) => !v)}
              >
                {qaOnly ? '显示全部' : '仅看异常'}
              </button>
            </div>
            <div className="mt-1.5 flex flex-col gap-1 max-h-[220px] overflow-y-auto">
              {qaSegments.length === 0 ? (
                <div className="py-4 text-center text-[12px]" style={{ color: 'var(--mu)' }}>
                  全部字幕已通过质检
                </div>
              ) : (
                qaSegments.map((s) => (
                  <button
                    key={s.id}
                    type="button"
                    onClick={() => {
                      setSelectedSegId(s.id);
                      seekTo(s.startSec + 0.02);
                      setQaPopoverOpen(false);
                    }}
                    className="w-full text-left px-2.5 py-2 rounded-lg hover:bg-[var(--s2)] cursor-pointer"
                  >
                    <div className="flex items-center gap-1.5">
                      <span className="sf-mono text-[11px]" style={{ color: 'var(--fa)' }}>
                        #{s.index}
                      </span>
                      {s.qaFlags.map((f) => (
                        <span key={f.code} className="sf-tag sf-tag-wa">
                          {f.label}
                        </span>
                      ))}
                    </div>
                    <div className="text-[12px] truncate mt-1">{s.targetText}</div>
                  </button>
                ))
              )}
            </div>
          </AnchoredPopover>

          {/* Export Split Button */}
          <div className="relative flex items-center">
            <button
              type="button"
              className="sf-btn sf-btn-primary h-8 rounded-r-none pr-2.5"
              onClick={() => void exportCurrentSubtitles('srt', viewMode === 'bilingual')}
            >
              <Download size={14} />
              导出
            </button>
            <button
              ref={exportBtnRef}
              type="button"
              className="sf-btn sf-btn-primary h-8 rounded-l-none pl-1.5 pr-2 border-l"
              style={{ borderLeftColor: 'rgba(255,255,255,0.28)' }}
              aria-label="选择导出格式"
              onClick={() => setExportMenuOpen((v) => !v)}
            >
              <ChevronDown size={13} />
            </button>

            <AnchoredPopover
              open={exportMenuOpen}
              anchorRef={exportBtnRef}
              onClose={() => setExportMenuOpen(false)}
              placement="bottom-end"
              width={270}
              className="p-1.5"
            >
              {EXPORT_FORMATS.map((item) => (
                <button
                  key={item.format}
                  type="button"
                  onClick={() => {
                    setExportMenuOpen(false);
                    void exportCurrentSubtitles(item.format, viewMode === 'bilingual');
                  }}
                  className="w-full text-left px-2.5 py-2 rounded-lg hover:bg-[var(--s2)] cursor-pointer"
                >
                  <div className="text-[12.5px] font-medium">{item.label}</div>
                  <div className="text-[11px]" style={{ color: 'var(--mu)' }}>
                    {item.desc}
                  </div>
                </button>
              ))}
            </AnchoredPopover>
          </div>
        </div>
      </div>

      {/* Main Split: Video Preview | Virtualized Subtitle List */}
      <div className="flex-1 min-h-0 grid grid-cols-[1fr_440px]">
        {/* Left: Video Stage & Controls */}
        <div className="flex flex-col min-w-0 p-5 gap-3">
          <div className="flex-1 min-h-0 grid place-items-center">
            <div
              className="relative w-full max-h-full aspect-video rounded-xl overflow-hidden"
              style={{ background: 'var(--video)', boxShadow: '0 0 0 1px var(--bd)' }}
            >
              {localVideoUrl ? (
                <video
                  ref={videoRef}
                  src={localVideoUrl}
                  className="w-full h-full object-contain bg-black"
                  onClick={togglePlay}
                />
              ) : (
                <>
                  {/* Stylized Storm Documentary Preview Fallback */}
                  <div
                    className="absolute inset-0"
                    style={{
                      background:
                        'radial-gradient(80% 60% at 70% 20%, rgba(99,102,241,0.35), transparent 60%), radial-gradient(60% 50% at 20% 90%, rgba(14,165,233,0.22), transparent 60%), linear-gradient(180deg, #0b1020, #05060a)',
                    }}
                  />
                  <svg
                    className="absolute inset-0 w-full h-full opacity-75 pointer-events-none"
                    viewBox="0 0 160 90"
                    preserveAspectRatio="none"
                  >
                    <path
                      d="M98 0 L90 30 L96 31 L84 58 L90 59 L78 90"
                      fill="none"
                      stroke="#C7D2FE"
                      strokeWidth="0.7"
                      style={{
                        opacity: boltFlash ? 1 : 0,
                        transition: boltFlash ? 'none' : 'opacity 0.55s ease',
                      }}
                    />
                  </svg>
                </>
              )}

              {/* Load local video button */}
              <input
                ref={fileVideoInputRef}
                type="file"
                accept="video/*"
                className="hidden"
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  if (file) {
                    const url = URL.createObjectURL(file);
                    setLocalVideoUrl(url);
                    showToast(`已载入本地视频预览：${file.name}`, 'ok');
                  }
                }}
              />
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  fileVideoInputRef.current?.click();
                }}
                className="absolute top-3 right-3 z-20 flex items-center gap-1.5 h-7 px-2.5 rounded-lg text-[11.5px] text-white/80 hover:text-white cursor-pointer transition-colors"
                style={{ background: 'rgba(0,0,0,0.45)', backdropFilter: 'blur(6px)' }}
                title="加载本地视频文件进行实时同步预览"
              >
                <Film size={12} />
                {localVideoUrl ? '更换视频' : '加载本地视频'}
              </button>

              {/* Real-time Bilingual Subtitle Overlay */}
              <div className="absolute left-0 right-0 bottom-[7%] text-center px-10 sf-sub-overlay text-white pointer-events-none z-10">
                {currentSegment && viewMode !== 'source' && (
                  <div className="text-[20px] font-medium leading-snug">
                    {currentSegment.targetText}
                  </div>
                )}
                {currentSegment && viewMode !== 'target' && (
                  <div className="text-[14px] opacity-80 mt-1">
                    {currentSegment.sourceText}
                  </div>
                )}
              </div>

              {/* Center Play Button Overlay */}
              <button
                type="button"
                onClick={togglePlay}
                aria-label={playing ? '暂停播放' : '开始播放'}
                className="absolute inset-0 grid place-items-center group cursor-pointer transition-opacity"
                style={{ opacity: playing ? 0 : 1 }}
              >
                <span className="w-14 h-14 rounded-full grid place-items-center bg-white/15 backdrop-blur-md text-white transition-transform group-hover:scale-105 group-hover:bg-white/25">
                  <Play size={22} fill="currentColor" />
                </span>
              </button>
            </div>
          </div>

          {/* Playback Controls Bar */}
          <div className="flex items-center gap-2 flex-none">
            <button
              type="button"
              className="sf-ib"
              title="上一条字幕 (↑)"
              aria-label="上一条字幕"
              onClick={() => stepSegment(-1)}
            >
              <SkipBack size={16} />
            </button>
            <button
              type="button"
              className="sf-ib w-9 h-9"
              style={{ background: 'var(--s2)', color: 'var(--tx)' }}
              title="播放 / 暂停 (Space)"
              aria-label={playing ? '暂停' : '播放'}
              onClick={togglePlay}
            >
              {playing ? <Pause size={16} /> : <Play size={16} fill="currentColor" />}
            </button>
            <button
              type="button"
              className="sf-ib"
              title="下一条字幕 (↓)"
              aria-label="下一条字幕"
              onClick={() => stepSegment(1)}
            >
              <SkipForward size={16} />
            </button>

            <span className="sf-mono text-[12.5px] ml-2">
              <span>{formatShortTime(currentTime, 1)}</span>{' '}
              <span style={{ color: 'var(--fa)' }}>/ {formatShortTime(durationSec, 1)}</span>
            </span>

            <div className="ml-auto flex items-center gap-2.5 text-[12px]" style={{ color: 'var(--mu)' }}>
              <button
                type="button"
                className="sf-tag sf-tag-mu sf-mono cursor-pointer hover:border-[var(--bd2)]"
                title="切换播放倍速"
                onClick={() => {
                  const idx = RATES.indexOf(playbackRate);
                  setPlaybackRate(RATES[(idx + 1) % RATES.length]);
                }}
              >
                {playbackRate.toFixed(playbackRate % 1 === 0 ? 1 : 2)}×
              </button>
              <span className="flex items-center gap-1">
                <span className="sf-kbd">Space</span>播放
              </span>
              <span className="flex items-center gap-1">
                <span className="sf-kbd">↑</span>
                <span className="sf-kbd">↓</span>切换
              </span>
              <span className="flex items-center gap-1">
                <span className="sf-kbd">R</span>重译
              </span>
              <span className="flex items-center gap-1">
                <span className="sf-kbd">[</span>
                <span className="sf-kbd">]</span>微调
              </span>
            </div>
          </div>
        </div>

        {/* Right: Virtualized Subtitle List */}
        <div
          className="border-l flex flex-col min-h-0"
          style={{ background: 'var(--s1)', borderColor: 'var(--bd)' }}
        >
          <div
            className="h-11 flex-none flex items-center px-4 border-b text-[12px]"
            style={{ borderColor: 'var(--bd)', color: 'var(--mu)' }}
          >
            <span className="font-medium sf-mono" style={{ color: 'var(--tx)' }}>
              {displayedSegments.length} 条字幕
            </span>
            <span className="mx-2" style={{ color: 'var(--fa)' }}>
              ·
            </span>
            <span className="sf-mono">平均 {avgCps} 字/秒</span>
            <button
              type="button"
              onClick={() => setQaOnly((v) => !v)}
              className="ml-auto flex items-center gap-1.5 cursor-pointer"
              style={{ color: qaOnly ? 'var(--wa)' : 'var(--mu)' }}
            >
              <span className="w-2 h-2 rounded-sm" style={{ background: 'var(--wa)' }} />
              {qaOnly ? '仅看需复核' : '需复核'}
            </button>
          </div>

          <div ref={listParentRef} className="flex-1 overflow-y-auto relative">
            <div
              style={{
                height: `${rowVirtualizer.getTotalSize()}px`,
                width: '100%',
                position: 'relative',
              }}
            >
              {rowVirtualizer.getVirtualItems().map((vRow) => {
                const seg = displayedSegments[vRow.index];
                if (!seg) return null;
                const isActive = seg.id === activeSegmentId;
                return (
                  <div
                    key={seg.id}
                    data-index={vRow.index}
                    ref={rowVirtualizer.measureElement}
                    style={{
                      position: 'absolute',
                      top: 0,
                      left: 0,
                      width: '100%',
                      transform: `translateY(${vRow.start}px)`,
                    }}
                  >
                    <SubtitleRow
                      segment={seg}
                      viewMode={viewMode}
                      isActive={isActive}
                      onSelect={() => {
                        setSelectedSegId(seg.id);
                        seekTo(seg.startSec + 0.02);
                      }}
                      onCommit={(patch) => void updateSegmentLocal(seg.id, patch)}
                      onConfirmNext={() => stepSegment(1)}
                      onRetranslate={() => void retranslateSegment(seg.id, 'polish')}
                      onSplit={() => void splitSegment(seg.id)}
                      onMergeNext={() => void mergeWithNextSegment(seg.id)}
                    />
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      </div>

      {/* Bottom 150px Canvas Waveform Timeline */}
      <WaveformTimeline
        durationSec={durationSec}
        currentTimeSec={currentTime}
        peaks={waveformPeaks}
        segments={segments}
        activeSegmentId={activeSegmentId}
        resolvedTheme={resolvedTheme}
        onSeek={seekTo}
        onSelectSegment={(seg) => {
          setSelectedSegId(seg.id);
          seekTo(seg.startSec + 0.02);
        }}
        onUpdateSegmentTiming={(id, startSec, endSec) =>
          void updateSegmentLocal(id, { startSec, endSec })
        }
      />

      {/* Find & Replace Modal */}
      {findModalOpen && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center p-4"
          style={{ background: 'rgba(0,0,0,0.48)', backdropFilter: 'blur(3px)' }}
          onClick={(e) => {
            if (e.target === e.currentTarget) setFindModalOpen(false);
          }}
        >
          <div className="sf-popover sf-pop-in w-[440px] max-w-full p-5">
            <div className="flex items-center justify-between mb-3">
              <div className="font-semibold text-[15px]">查找与替换</div>
              <button type="button" className="sf-ib" onClick={() => setFindModalOpen(false)}>
                <X size={16} />
              </button>
            </div>

            <div className="flex flex-col gap-3">
              <div>
                <label className="text-[12px] block mb-1" style={{ color: 'var(--mu)' }}>
                  查找内容
                </label>
                <input
                  autoFocus
                  value={findQuery}
                  onChange={(e) => setFindQuery(e.target.value)}
                  placeholder={useRegex ? '输入正则表达式，例如 \\d+\\s*年' : '输入关键词…'}
                  className="sf-input w-full"
                />
              </div>

              <div>
                <label className="text-[12px] block mb-1" style={{ color: 'var(--mu)' }}>
                  替换为
                </label>
                <input
                  value={replaceQuery}
                  onChange={(e) => setReplaceQuery(e.target.value)}
                  placeholder="替换文本…"
                  className="sf-input w-full"
                />
              </div>

              <div className="flex items-center justify-between pt-1">
                <label className="flex items-center gap-2 text-[12.5px] cursor-pointer">
                  <input
                    type="checkbox"
                    checked={useRegex}
                    onChange={(e) => setUseRegex(e.target.checked)}
                    className="accent-[var(--ac)]"
                  />
                  启用正则表达式
                </label>

                <div className="sf-seg">
                  <button
                    type="button"
                    className={replaceField === 'target' ? 'active' : ''}
                    onClick={() => setReplaceField('target')}
                  >
                    译文
                  </button>
                  <button
                    type="button"
                    className={replaceField === 'source' ? 'active' : ''}
                    onClick={() => setReplaceField('source')}
                  >
                    原文
                  </button>
                  <button
                    type="button"
                    className={replaceField === 'both' ? 'active' : ''}
                    onClick={() => setReplaceField('both')}
                  >
                    双语
                  </button>
                </div>
              </div>
            </div>

            <div className="flex justify-end gap-2 mt-5">
              <button
                type="button"
                className="sf-btn sf-btn-ghost"
                onClick={() => setFindModalOpen(false)}
              >
                取消
              </button>
              <button
                type="button"
                className="sf-btn sf-btn-primary"
                disabled={!findQuery}
                onClick={() => void handleBulkReplace()}
              >
                全部替换
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

interface SubtitleRowProps {
  segment: SubtitleSegment;
  viewMode: EditorViewMode;
  isActive: boolean;
  onSelect: () => void;
  onCommit: (patch: Partial<SubtitleSegment>) => void;
  onConfirmNext: () => void;
  onRetranslate: () => void;
  onSplit: () => void;
  onMergeNext: () => void;
}

function AutoGrowTextarea({
  value,
  onChange,
  onBlur,
  onConfirmNext,
  ariaLabel,
  className,
  style,
}: {
  value: string;
  onChange: (next: string) => void;
  onBlur: () => void;
  onConfirmNext: () => void;
  ariaLabel: string;
  className: string;
  style?: React.CSSProperties;
}) {
  const ref = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${el.scrollHeight}px`;
  }, [value]);

  return (
    <textarea
      ref={ref}
      rows={1}
      value={value}
      onClick={(e) => e.stopPropagation()}
      onChange={(e) => onChange(e.target.value)}
      onBlur={onBlur}
      onKeyDown={(e) => {
        if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
          e.preventDefault();
          onBlur();
          e.currentTarget.blur();
          onConfirmNext();
        }
      }}
      aria-label={ariaLabel}
      className={className}
      style={style}
    />
  );
}

function SubtitleRow({
  segment,
  viewMode,
  isActive,
  onSelect,
  onCommit,
  onConfirmNext,
  onRetranslate,
  onSplit,
  onMergeNext,
}: SubtitleRowProps) {
  const [draftTarget, setDraftTarget] = useState(segment.targetText);
  const [draftSource, setDraftSource] = useState(segment.sourceText);

  useEffect(() => {
    setDraftTarget(segment.targetText);
  }, [segment.targetText]);

  useEffect(() => {
    setDraftSource(segment.sourceText);
  }, [segment.sourceText]);

  const flushTarget = () => {
    if (draftTarget !== segment.targetText) {
      onCommit({ targetText: draftTarget });
    }
  };

  const flushSource = () => {
    if (draftSource !== segment.sourceText) {
      onCommit({ sourceText: draftSource });
    }
  };

  return (
    <div
      onClick={onSelect}
      className="group relative flex gap-2.5 px-3.5 py-2.5 border-b cursor-pointer transition-colors"
      style={{
        borderColor: 'var(--bd)',
        background: isActive ? 'var(--acs)' : 'transparent',
      }}
    >
      {isActive && (
        <span
          className="absolute left-0 top-0 bottom-0 w-[2px]"
          style={{ background: 'var(--ac)' }}
        />
      )}

      <div className="w-6 flex-none sf-mono text-[11.5px] pt-0.5" style={{ color: 'var(--fa)' }}>
        {segment.index}
      </div>

      <div className="flex-1 min-w-0">
        <div className="flex items-center gap-2 sf-mono text-[11px]" style={{ color: 'var(--fa)' }}>
          <span>
            {formatSrtTime(segment.startSec)} → {formatSrtTime(segment.endSec)}
          </span>
          {segment.qaFlags.map((flag) => (
            <span key={flag.code} className="sf-tag sf-tag-wa">
              {flag.label}
            </span>
          ))}

          {/* Hover / Active Per-Row Quick Actions */}
          <div className="ml-auto flex items-center gap-0.5 opacity-0 group-hover:opacity-100 focus-within:opacity-100 transition-opacity">
            <button
              type="button"
              className="sf-ib w-6 h-6"
              title="精修重译此条 (R)"
              aria-label="重译此条"
              onClick={(e) => {
                e.stopPropagation();
                onRetranslate();
              }}
            >
              <RefreshCw size={12} />
            </button>
            <button
              type="button"
              className="sf-ib w-6 h-6"
              title="拆分字幕"
              aria-label="拆分字幕"
              onClick={(e) => {
                e.stopPropagation();
                onSplit();
              }}
            >
              <Scissors size={12} />
            </button>
            <button
              type="button"
              className="sf-ib w-6 h-6"
              title="与下一条合并"
              aria-label="与下一条合并"
              onClick={(e) => {
                e.stopPropagation();
                onMergeNext();
              }}
            >
              <Merge size={12} />
            </button>
          </div>
        </div>

        {viewMode !== 'target' && (
          <AutoGrowTextarea
            value={draftSource}
            onChange={setDraftSource}
            onBlur={flushSource}
            onConfirmNext={onConfirmNext}
            ariaLabel={`第 ${segment.index} 条原文`}
            className="block w-full resize-none overflow-hidden bg-transparent outline-none text-[12.5px] mt-1 leading-relaxed rounded px-1 -mx-1 focus:bg-[var(--s1)] focus:shadow-[0_0_0_2px_var(--ac)]"
            style={{ color: 'var(--mu)' }}
          />
        )}

        {viewMode !== 'source' && (
          <AutoGrowTextarea
            value={draftTarget}
            onChange={setDraftTarget}
            onBlur={flushTarget}
            onConfirmNext={onConfirmNext}
            ariaLabel={`第 ${segment.index} 条译文`}
            className="block w-full resize-none overflow-hidden bg-transparent outline-none text-[14px] mt-0.5 leading-relaxed rounded px-1 -mx-1 focus:bg-[var(--s1)] focus:shadow-[0_0_0_2px_var(--ac)]"
          />
        )}
      </div>
    </div>
  );
}
