import { useEffect, useMemo, useRef, useState } from 'react';
import { ZoomIn, ZoomOut } from 'lucide-react';
import type { SubtitleSegment } from '../types/subforge';
import { formatShortTime } from '../lib/format';

interface WaveformTimelineProps {
  durationSec: number;
  currentTimeSec: number;
  peaks: number[];
  segments: SubtitleSegment[];
  activeSegmentId: string | null;
  resolvedTheme: 'dark' | 'light';
  onSeek: (timeSec: number) => void;
  onSelectSegment: (seg: SubtitleSegment) => void;
  onUpdateSegmentTiming: (segmentId: string, startSec: number, endSec: number) => void;
}

interface DragState {
  segmentId: string;
  mode: 'move' | 'resize-left' | 'resize-right';
  originClientX: number;
  origStart: number;
  origEnd: number;
  containerWidth: number;
}

export function WaveformTimeline({
  durationSec,
  currentTimeSec,
  peaks,
  segments,
  activeSegmentId,
  resolvedTheme,
  onSeek,
  onSelectSegment,
  onUpdateSegmentTiming,
}: WaveformTimelineProps) {
  const [zoom, setZoom] = useState(1);
  const [resizeTick, setResizeTick] = useState(0);
  const [dragPreview, setDragPreview] = useState<{ id: string; start: number; end: number } | null>(null);
  const dragRef = useRef<DragState | null>(null);
  const scrubRef = useRef(false);
  const trackRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);

  const safeDur = Math.max(1, durationSec);

  useEffect(() => {
    const el = trackRef.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(() => setResizeTick((n) => n + 1));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Draw crisp high-DPI Canvas waveform with accent indigo for played region
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const parent = canvas.parentElement;
    if (!parent) return;

    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const width = Math.max(300, parent.clientWidth);
    const height = 56;
    canvas.width = Math.floor(width * dpr);
    canvas.height = Math.floor(height * dpr);
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;

    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);

    const styles = getComputedStyle(document.documentElement);
    const accent = styles.getPropertyValue('--ac').trim() || '#7C6CFF';
    const faint = styles.getPropertyValue('--fa').trim() || '#55555F';

    const count = peaks.length || 300;
    const playedRatio = Math.max(0, Math.min(1, currentTimeSec / safeDur));
    const playedX = playedRatio * width;
    const step = width / count;
    const barW = Math.max(1.2, Math.min(2.6, step * 0.62));

    for (let i = 0; i < count; i++) {
      const val = peaks[i] ?? 0.1;
      const barH = Math.max(3, Math.min(height - 4, val * (height - 4)));
      const x = i * step;
      const y = (height - barH) / 2;
      const isPlayed = x + barW * 0.5 <= playedX;

      ctx.fillStyle = isPlayed ? accent : faint;
      ctx.globalAlpha = isPlayed ? 0.95 : resolvedTheme === 'dark' ? 0.52 : 0.42;
      ctx.beginPath();
      ctx.roundRect(x, y, barW, barH, 1);
      ctx.fill();
    }
    ctx.globalAlpha = 1;
  }, [peaks, currentTimeSec, safeDur, zoom, resolvedTheme, resizeTick]);

  // Global mouse listeners for scrubbing and dragging subtitle blocks
  useEffect(() => {
    const onMouseMove = (e: MouseEvent) => {
      if (dragRef.current) {
        const d = dragRef.current;
        const deltaSec = ((e.clientX - d.originClientX) / Math.max(1, d.containerWidth)) * safeDur;
        let nextStart = d.origStart;
        let nextEnd = d.origEnd;
        const dur = d.origEnd - d.origStart;

        if (d.mode === 'move') {
          nextStart = Math.max(0, Math.min(safeDur - dur, d.origStart + deltaSec));
          nextEnd = nextStart + dur;
        } else if (d.mode === 'resize-left') {
          nextStart = Math.max(0, Math.min(d.origEnd - 0.4, d.origStart + deltaSec));
        } else {
          nextEnd = Math.min(safeDur, Math.max(d.origStart + 0.4, d.origEnd + deltaSec));
        }

        setDragPreview({
          id: d.segmentId,
          start: Number(nextStart.toFixed(2)),
          end: Number(nextEnd.toFixed(2)),
        });
        return;
      }

      if (scrubRef.current && trackRef.current) {
        const rect = trackRef.current.getBoundingClientRect();
        const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
        onSeek(ratio * safeDur);
      }
    };

    const onMouseUp = () => {
      if (dragRef.current) {
        const currentDrag = dragRef.current;
        dragRef.current = null;
        setDragPreview((prev) => {
          if (prev && prev.id === currentDrag.segmentId) {
            if (prev.start !== currentDrag.origStart || prev.end !== currentDrag.origEnd) {
              onUpdateSegmentTiming(prev.id, prev.start, prev.end);
            }
          }
          return null;
        });
      }
      scrubRef.current = false;
    };

    window.addEventListener('mousemove', onMouseMove);
    window.addEventListener('mouseup', onMouseUp);
    return () => {
      window.removeEventListener('mousemove', onMouseMove);
      window.removeEventListener('mouseup', onMouseUp);
    };
  }, [safeDur, onSeek, onUpdateSegmentTiming]);

  const ticks = useMemo(() => {
    const step = zoom >= 3 ? 2 : zoom >= 2 ? 3 : 5;
    const out: number[] = [];
    for (let t = 0; t <= safeDur; t += step) {
      out.push(t);
    }
    return out;
  }, [safeDur, zoom]);

  const startBlockDrag = (
    e: React.MouseEvent,
    seg: SubtitleSegment,
    mode: DragState['mode'],
  ) => {
    e.stopPropagation();
    const width = trackRef.current?.clientWidth ?? 1000;
    dragRef.current = {
      segmentId: seg.id,
      mode,
      originClientX: e.clientX,
      origStart: seg.startSec,
      origEnd: seg.endSec,
      containerWidth: width,
    };
    setDragPreview({ id: seg.id, start: seg.startSec, end: seg.endSec });
  };

  const playheadPct = Math.max(0, Math.min(100, (currentTimeSec / safeDur) * 100));

  return (
    <div
      className="h-[150px] flex-none border-t px-5 pt-2 pb-2.5 flex flex-col gap-1.5 select-none"
      style={{ background: 'var(--s1)', borderColor: 'var(--bd)' }}
    >
      {/* Top Bar: Time Ruler info + Zoom controls */}
      <div className="flex items-center justify-between h-5">
        <div className="text-[11px] sf-mono flex items-center gap-2" style={{ color: 'var(--mu)' }}>
          <span>波形时间轴</span>
          <span style={{ color: 'var(--fa)' }}>·</span>
          <span>点击波形跳转，拖拽字幕块微调起止时间</span>
        </div>
        <div className="flex items-center gap-1">
          <button
            type="button"
            className="sf-ib w-6 h-6"
            title="缩小时间轴"
            aria-label="缩小时间轴"
            onClick={() => setZoom((z) => Math.max(1, Number((z - 0.5).toFixed(1))))}
          >
            <ZoomOut size={13} />
          </button>
          <span className="text-[11px] sf-mono w-9 text-center" style={{ color: 'var(--mu)' }}>
            {zoom.toFixed(1)}×
          </span>
          <button
            type="button"
            className="sf-ib w-6 h-6"
            title="放大时间轴"
            aria-label="放大时间轴"
            onClick={() => setZoom((z) => Math.min(4, Number((z + 0.5).toFixed(1))))}
          >
            <ZoomIn size={13} />
          </button>
        </div>
      </div>

      {/* Scrollable Track Container */}
      <div className="flex-1 overflow-x-auto overflow-y-hidden min-h-0">
        <div
          ref={trackRef}
          className="relative h-full cursor-pointer"
          style={{ width: `${zoom * 100}%`, minWidth: '100%' }}
          onMouseDown={(e) => {
            scrubRef.current = true;
            const rect = e.currentTarget.getBoundingClientRect();
            const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
            onSeek(ratio * safeDur);
          }}
        >
          {/* Ruler */}
          <div className="relative h-4 text-[10.5px] sf-mono" style={{ color: 'var(--fa)' }}>
            {ticks.map((tick) => (
              <span
                key={tick}
                className="absolute top-0"
                style={{ left: `${(tick / safeDur) * 100}%` }}
              >
                {formatShortTime(tick, 0)}
              </span>
            ))}
          </div>

          {/* Canvas Waveform */}
          <div className="relative h-[56px]">
            <canvas ref={canvasRef} className="block w-full h-[56px]" />
          </div>

          {/* Subtitle Blocks Track */}
          <div className="relative h-[28px] mt-1">
            {segments.map((seg) => {
              const effectiveStart = dragPreview?.id === seg.id ? dragPreview.start : seg.startSec;
              const effectiveEnd = dragPreview?.id === seg.id ? dragPreview.end : seg.endSec;
              const leftPct = (effectiveStart / safeDur) * 100;
              const widthPct = Math.max(0.8, ((effectiveEnd - effectiveStart) / safeDur) * 100);
              const isActive = seg.id === activeSegmentId;
              const hasQa = seg.qaFlags.length > 0;

              return (
                <div
                  key={seg.id}
                  onMouseDown={(e) => startBlockDrag(e, seg, 'move')}
                  onClick={(e) => {
                    e.stopPropagation();
                    onSelectSegment(seg);
                  }}
                  title={`${formatShortTime(effectiveStart, 1)} → ${formatShortTime(effectiveEnd, 1)} · ${seg.targetText}`}
                  className="absolute top-0 bottom-0 rounded-[6px] px-1.5 text-[11px] leading-[26px] truncate cursor-grab active:cursor-grabbing transition-colors group"
                  style={{
                    left: `${leftPct}%`,
                    width: `${widthPct}%`,
                    background: isActive ? 'var(--ac)' : 'var(--acs)',
                    color: isActive ? '#ffffff' : 'var(--ac2)',
                    border: `1px solid ${
                      hasQa
                        ? 'var(--wa)'
                        : isActive
                          ? 'var(--ac)'
                          : 'color-mix(in srgb, var(--ac) 35%, transparent)'
                    }`,
                  }}
                >
                  {/* Left trim handle */}
                  <span
                    className="absolute left-0 top-0 bottom-0 w-1.5 cursor-ew-resize"
                    onMouseDown={(e) => startBlockDrag(e, seg, 'resize-left')}
                  />
                  {seg.targetText}
                  {/* Right trim handle */}
                  <span
                    className="absolute right-0 top-0 bottom-0 w-1.5 cursor-ew-resize"
                    onMouseDown={(e) => startBlockDrag(e, seg, 'resize-right')}
                  />
                </div>
              );
            })}
          </div>

          {/* Playhead */}
          <div
            className="absolute top-4 bottom-0 w-px pointer-events-none z-20"
            style={{ left: `${playheadPct}%`, background: 'var(--tx)' }}
          >
            <div
              className="absolute -top-1 -left-[5px] w-[11px] h-[11px] rounded-[3px] rotate-45"
              style={{ background: 'var(--tx)' }}
            />
          </div>
        </div>
      </div>
    </div>
  );
}
