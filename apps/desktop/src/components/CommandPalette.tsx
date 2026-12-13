import { useEffect, useMemo, useRef, useState } from 'react';
import {
  BookOpen,
  Captions,
  Cpu,
  Download,
  ListTodo,
  Plus,
  Search,
  SlidersHorizontal,
  Sparkles,
  SunMoon,
} from 'lucide-react';
import { useAppStore } from '../store/useAppStore';

interface PaletteItem {
  id: string;
  section: 'command' | 'project';
  label: string;
  sublabel?: string;
  shortcut?: string;
  icon?: typeof Plus;
  gradient?: string;
  run: () => void;
}

export function CommandPalette() {
  const open = useAppStore((s) => s.commandPaletteOpen);
  const setOpen = useAppStore((s) => s.setCommandPaletteOpen);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const triggerNewTaskFocus = useAppStore((s) => s.triggerNewTaskFocus);
  const toggleTheme = useAppStore((s) => s.toggleTheme);
  const setOnboardingOpen = useAppStore((s) => s.setOnboardingOpen);
  const exportCurrentSubtitles = useAppStore((s) => s.exportCurrentSubtitles);
  const projects = useAppStore((s) => s.projects);
  const openProjectInEditor = useAppStore((s) => s.openProjectInEditor);

  const [query, setQuery] = useState('');
  const [selectedIndex, setSelectedIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    setQuery('');
    setSelectedIndex(0);
    const focusTimer = window.setTimeout(() => inputRef.current?.focus(), 10);
    const onWindowKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        setOpen(false);
      }
    };
    window.addEventListener('keydown', onWindowKeyDown);
    return () => {
      window.clearTimeout(focusTimer);
      window.removeEventListener('keydown', onWindowKeyDown);
    };
  }, [open, setOpen]);

  const items = useMemo<PaletteItem[]>(() => {
    const commands: PaletteItem[] = [
      {
        id: 'cmd-new',
        section: 'command',
        label: '新建翻译任务',
        shortcut: 'N',
        icon: Plus,
        run: () => triggerNewTaskFocus(),
      },
      {
        id: 'cmd-editor',
        section: 'command',
        label: '打开字幕编辑器',
        shortcut: 'E',
        icon: Captions,
        run: () => setActiveView('editor'),
      },
      {
        id: 'cmd-tasks',
        section: 'command',
        label: '查看任务队列',
        shortcut: 'T',
        icon: ListTodo,
        run: () => setActiveView('tasks'),
      },
      {
        id: 'cmd-export',
        section: 'command',
        label: '导出当前字幕为双语 SRT',
        icon: Download,
        run: () => void exportCurrentSubtitles('srt', true),
      },
      {
        id: 'cmd-theme',
        section: 'command',
        label: '切换深色 / 浅色主题',
        icon: SunMoon,
        run: () => toggleTheme(),
      },
      {
        id: 'cmd-models',
        section: 'command',
        label: '管理模型与云端服务',
        icon: Cpu,
        run: () => setActiveView('models'),
      },
      {
        id: 'cmd-glossary',
        section: 'command',
        label: '打开术语库',
        icon: BookOpen,
        run: () => setActiveView('glossary'),
      },
      {
        id: 'cmd-settings',
        section: 'command',
        label: '打开设置',
        icon: SlidersHorizontal,
        run: () => setActiveView('settings'),
      },
      {
        id: 'cmd-onboarding',
        section: 'command',
        label: '重放首次启动向导',
        icon: Sparkles,
        run: () => setOnboardingOpen(true),
      },
    ];

    const recent: PaletteItem[] = projects.slice(0, 4).map((p) => ({
      id: `proj-${p.id}`,
      section: 'project',
      label: p.name,
      sublabel: p.updatedAtLabel,
      gradient: p.thumbnailGradient,
      run: () => void openProjectInEditor(p.id),
    }));

    const q = query.trim().toLowerCase();
    const all = [...commands, ...recent];
    if (!q) return all;
    return all.filter(
      (item) =>
        item.label.toLowerCase().includes(q) ||
        (item.sublabel && item.sublabel.toLowerCase().includes(q)),
    );
  }, [
    query,
    projects,
    triggerNewTaskFocus,
    setActiveView,
    exportCurrentSubtitles,
    toggleTheme,
    setOnboardingOpen,
    openProjectInEditor,
  ]);

  useEffect(() => {
    setSelectedIndex((prev) => Math.min(prev, Math.max(0, items.length - 1)));
  }, [items.length]);

  if (!open) return null;

  const commandItems = items.filter((i) => i.section === 'command');
  const projectItems = items.filter((i) => i.section === 'project');

  const execute = (item: PaletteItem) => {
    setOpen(false);
    item.run();
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center pt-[14vh]"
      style={{ background: 'rgba(0,0,0,0.45)', backdropFilter: 'blur(3px)' }}
      onClick={(e) => {
        if (e.target === e.currentTarget) setOpen(false);
      }}
      role="dialog"
      aria-modal="true"
      aria-label="命令面板"
    >
      <div className="sf-popover sf-pop-in w-[560px] max-w-[92vw] overflow-hidden">
        <div
          className="flex items-center gap-2.5 px-4 h-12 border-b"
          style={{ borderColor: 'var(--bd)' }}
        >
          <Search size={16} style={{ color: 'var(--mu)' }} />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelectedIndex(0);
            }}
            onKeyDown={(e) => {
              if (e.key === 'ArrowDown') {
                e.preventDefault();
                setSelectedIndex((i) => (items.length ? (i + 1) % items.length : 0));
              } else if (e.key === 'ArrowUp') {
                e.preventDefault();
                setSelectedIndex((i) => (items.length ? (i - 1 + items.length) % items.length : 0));
              } else if (e.key === 'Enter' && items[selectedIndex]) {
                e.preventDefault();
                execute(items[selectedIndex]);
              } else if (e.key === 'Escape') {
                e.preventDefault();
                setOpen(false);
              }
            }}
            placeholder="输入命令或搜索项目…"
            className="flex-1 bg-transparent outline-none text-[14px]"
          />
          <button
            type="button"
            className="sf-kbd cursor-pointer hover:border-[var(--ac)]"
            aria-label="关闭命令面板"
            onClick={() => setOpen(false)}
          >
            Esc
          </button>
        </div>

        <div className="p-2 max-h-[360px] overflow-y-auto">
          {items.length === 0 ? (
            <div className="py-10 text-center text-[13px]" style={{ color: 'var(--mu)' }}>
              没有找到匹配的命令或项目
            </div>
          ) : (
            <>
              {commandItems.length > 0 && (
                <>
                  <div className="text-[11px] px-3 pt-1 pb-1.5" style={{ color: 'var(--fa)' }}>
                    命令
                  </div>
                  {commandItems.map((item) => {
                    const globalIdx = items.indexOf(item);
                    const Icon = item.icon;
                    const active = globalIdx === selectedIndex;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        onMouseEnter={() => setSelectedIndex(globalIdx)}
                        onClick={() => execute(item)}
                        className="w-full flex items-center gap-2.5 h-[38px] px-3 rounded-lg text-left transition-colors cursor-pointer"
                        style={{ background: active ? 'var(--s2)' : 'transparent' }}
                      >
                        {Icon && <Icon size={16} style={{ color: 'var(--mu)' }} />}
                        <span>{item.label}</span>
                        {item.shortcut && <span className="sf-kbd ml-auto">{item.shortcut}</span>}
                      </button>
                    );
                  })}
                </>
              )}

              {projectItems.length > 0 && (
                <>
                  <div className="text-[11px] px-3 pt-3 pb-1.5" style={{ color: 'var(--fa)' }}>
                    最近项目
                  </div>
                  {projectItems.map((item) => {
                    const globalIdx = items.indexOf(item);
                    const active = globalIdx === selectedIndex;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        onMouseEnter={() => setSelectedIndex(globalIdx)}
                        onClick={() => execute(item)}
                        className="w-full flex items-center gap-2.5 h-[38px] px-3 rounded-lg text-left transition-colors cursor-pointer"
                        style={{ background: active ? 'var(--s2)' : 'transparent' }}
                      >
                        <span
                          className="w-4 h-3 rounded-[3px] flex-none"
                          style={{ background: item.gradient }}
                        />
                        <span className="truncate">{item.label}</span>
                        {item.sublabel && (
                          <span className="ml-auto text-[11.5px] flex-none" style={{ color: 'var(--mu)' }}>
                            {item.sublabel}
                          </span>
                        )}
                      </button>
                    );
                  })}
                </>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
