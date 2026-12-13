import { useRef, useState } from 'react';
import {
  BookOpen,
  Captions,
  Cpu,
  Home,
  ListTodo,
  MoreHorizontal,
  Plus,
  SlidersHorizontal,
  Sparkles,
  HardDrive,
} from 'lucide-react';
import { useAppStore } from '../store/useAppStore';
import { AnchoredPopover } from './AnchoredPopover';
import type { ViewId } from '../types/subforge';

const PRIMARY_NAV: Array<{ id: ViewId; label: string; icon: typeof Home }> = [
  { id: 'home', label: '首页', icon: Home },
  { id: 'tasks', label: '任务队列', icon: ListTodo },
  { id: 'editor', label: '字幕编辑', icon: Captions },
];

const RESOURCE_NAV: Array<{ id: ViewId; label: string; icon: typeof Cpu }> = [
  { id: 'models', label: '模型与服务', icon: Cpu },
  { id: 'glossary', label: '术语库', icon: BookOpen },
  { id: 'settings', label: '设置', icon: SlidersHorizontal },
];

export function Sidebar() {
  const activeView = useAppStore((s) => s.activeView);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const triggerNewTaskFocus = useAppStore((s) => s.triggerNewTaskFocus);
  const projects = useAppStore((s) => s.projects);
  const hardware = useAppStore((s) => s.hardware);
  const gpuHistory = useAppStore((s) => s.gpuHistory);
  const settings = useAppStore((s) => s.settings);
  const updateSettings = useAppStore((s) => s.updateSettings);
  const showToast = useAppStore((s) => s.showToast);

  const [modeMenuOpen, setModeMenuOpen] = useState(false);
  const modeAnchorRef = useRef<HTMLDivElement>(null);

  const activeJobsCount = projects.filter((p) => p.status === 'running' || p.status === 'queued').length;

  const switchMode = async (mode: 'local_first' | 'cloud_boost') => {
    setModeMenuOpen(false);
    await updateSettings({
      userMode: mode,
      localFirstMode: mode === 'local_first',
    });
    showToast(mode === 'local_first' ? '已切换至本地优先模式（隐私、离线免费）' : '已切换至云端加速模式（更快更准）', 'ac');
  };

  return (
    <aside
      className="w-[224px] flex-none flex flex-col border-r px-3 pt-4 pb-3 select-none"
      style={{ background: 'var(--s1)', borderColor: 'var(--bd)' }}
    >
      {/* Brand */}
      <div className="flex items-center gap-2.5 px-2 mb-5">
        <div
          className="w-7 h-7 rounded-lg grid place-items-center flex-none"
          style={{
            background: 'linear-gradient(135deg, #8B7BFF, #5B4BFF)',
            boxShadow: '0 4px 12px -2px rgba(91, 75, 255, 0.6)',
          }}
        >
          <svg
            width="16"
            height="16"
            viewBox="0 0 24 24"
            fill="none"
            stroke="#ffffff"
            strokeWidth="2.4"
            strokeLinecap="round"
            aria-hidden="true"
          >
            <path d="M6 15h5M14 15h4M6 11h3M12 11h6" />
          </svg>
        </div>
        <span className="font-semibold text-[15px] tracking-[-0.01em]">SubForge</span>
        <span className="sf-tag sf-tag-mu ml-auto">Beta</span>
      </div>

      {/* Primary New Task CTA */}
      <button
        type="button"
        className="sf-btn sf-btn-primary w-full mb-4"
        onClick={triggerNewTaskFocus}
      >
        <Plus size={16} strokeWidth={2} />
        新建任务
      </button>

      {/* Navigation */}
      <nav className="flex flex-col gap-0.5" aria-label="主导航">
        {PRIMARY_NAV.map((item) => {
          const Icon = item.icon;
          const isActive = activeView === item.id;
          return (
            <button
              key={item.id}
              type="button"
              className={`sf-nav ${isActive ? 'active' : ''}`}
              onClick={() => setActiveView(item.id)}
              aria-current={isActive ? 'page' : undefined}
            >
              <Icon size={17} strokeWidth={1.75} />
              <span>{item.label}</span>
              {item.id === 'tasks' && activeJobsCount > 0 && (
                <span className="ml-auto sf-tag sf-tag-ac sf-mono">{activeJobsCount}</span>
              )}
            </button>
          );
        })}

        <div
          className="text-[11px] font-medium px-2.5 mt-4 mb-1.5 tracking-wide"
          style={{ color: 'var(--fa)' }}
        >
          资源
        </div>

        {RESOURCE_NAV.map((item) => {
          const Icon = item.icon;
          const isActive = activeView === item.id;
          return (
            <button
              key={item.id}
              type="button"
              className={`sf-nav ${isActive ? 'active' : ''}`}
              onClick={() => setActiveView(item.id)}
              aria-current={isActive ? 'page' : undefined}
            >
              <Icon size={17} strokeWidth={1.75} />
              <span>{item.label}</span>
            </button>
          );
        })}
      </nav>

      {/* Bottom GPU Telemetry + User Mode */}
      <div className="mt-auto">
        <div
          className="rounded-xl p-3 border"
          style={{ background: 'var(--s2)', borderColor: 'var(--bd)' }}
        >
          <div className="flex items-center gap-2 mb-2.5">
            <span
              className={`w-1.5 h-1.5 rounded-full flex-none ${activeJobsCount > 0 ? 'sf-pulse' : ''}`}
              style={{ background: activeJobsCount > 0 ? 'var(--ok)' : 'var(--mu)' }}
            />
            <span className="text-[12px] font-medium truncate">{hardware.gpuName}</span>
            <span
              className="ml-auto text-[11px] sf-mono flex-none"
              style={{ color: 'var(--mu)' }}
            >
              {activeJobsCount > 0 || hardware.gpuUtilizationPct > 0
                ? `${hardware.gpuUtilizationPct}%`
                : '待机'}
            </span>
          </div>

          <div className="flex items-end gap-[3px] h-7" aria-hidden="true">
            {gpuHistory.map((val, idx) => {
              const barPct = activeJobsCount > 0 ? Math.max(14, Math.min(100, val)) : 14;
              return (
                <span
                  key={idx}
                  className="flex-1 rounded-sm"
                  style={{
                    height: `${barPct}%`,
                    background: activeJobsCount > 0 ? 'var(--ac)' : 'var(--fa)',
                    opacity:
                      activeJobsCount > 0
                        ? 0.25 + (idx / Math.max(1, gpuHistory.length - 1)) * 0.75
                        : 0.28,
                    transition: activeJobsCount > 0 ? 'height 300ms ease' : 'none',
                  }}
                />
              );
            })}
          </div>

          <div
            className="flex justify-between text-[11px] mt-2 sf-mono"
            style={{ color: 'var(--mu)' }}
          >
            <span>
              VRAM {hardware.vramUsedGb.toFixed(1)}/{hardware.vramTotalGb} GB
            </span>
            <span>{hardware.cudaVersion ? `CUDA ${hardware.cudaVersion}` : hardware.backend.toUpperCase()}</span>
          </div>
        </div>

        {/* User Footer */}
        <div ref={modeAnchorRef} className="relative flex items-center gap-2.5 px-2 mt-3">
          <div
            className="w-7 h-7 rounded-full grid place-items-center text-[12px] font-semibold text-white flex-none"
            style={{ background: 'linear-gradient(135deg, #F59E0B, #EF4444)' }}
          >
            L
          </div>
          <div className="leading-tight min-w-0">
            <div className="text-[12.5px] font-medium truncate">Lin</div>
            <div className="text-[11px] truncate" style={{ color: 'var(--mu)' }}>
              {settings.userMode === 'local_first' ? '本地优先模式' : '云端加速模式'}
            </div>
          </div>
          <button
            type="button"
            className="sf-ib ml-auto"
            aria-label="切换运行模式"
            title="切换运行模式"
            onClick={() => setModeMenuOpen((v) => !v)}
          >
            <MoreHorizontal size={16} />
          </button>

          <AnchoredPopover
            open={modeMenuOpen}
            anchorRef={modeAnchorRef}
            onClose={() => setModeMenuOpen(false)}
            placement="top-start"
            width={200}
            className="p-1.5"
          >
            <button
              type="button"
              className="w-full flex items-center gap-2 px-2.5 py-2 rounded-lg text-left text-[12.5px] transition-colors hover:bg-[var(--s2)] cursor-pointer"
              onClick={() => void switchMode('local_first')}
            >
              <HardDrive size={14} style={{ color: settings.userMode === 'local_first' ? 'var(--ac2)' : 'var(--mu)' }} />
              <div className="min-w-0">
                <div className="font-medium">本地优先模式</div>
                <div className="text-[11px]" style={{ color: 'var(--mu)' }}>离线免费、零上传</div>
              </div>
            </button>
            <button
              type="button"
              className="w-full flex items-center gap-2 px-2.5 py-2 rounded-lg text-left text-[12.5px] transition-colors hover:bg-[var(--s2)] cursor-pointer"
              onClick={() => void switchMode('cloud_boost')}
            >
              <Sparkles size={14} style={{ color: settings.userMode === 'cloud_boost' ? 'var(--ac2)' : 'var(--mu)' }} />
              <div className="min-w-0">
                <div className="font-medium">云端加速模式</div>
                <div className="text-[11px]" style={{ color: 'var(--mu)' }}>高并发、上下文更准</div>
              </div>
            </button>
          </AnchoredPopover>
        </div>
      </div>
    </aside>
  );
}
