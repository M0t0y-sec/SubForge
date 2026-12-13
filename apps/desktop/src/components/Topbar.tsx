import { useRef, useState } from 'react';
import { Bell, CheckCheck, Moon, Search, Sparkles, Sun } from 'lucide-react';
import { useAppStore } from '../store/useAppStore';
import { AnchoredPopover } from './AnchoredPopover';
import type { ViewId } from '../types/subforge';

const VIEW_TITLES: Record<ViewId, string> = {
  home: '首页',
  tasks: '任务队列',
  editor: '字幕编辑',
  models: '模型与服务',
  glossary: '术语库',
  settings: '设置',
};

export function Topbar() {
  const activeView = useAppStore((s) => s.activeView);
  const resolvedTheme = useAppStore((s) => s.resolvedTheme);
  const toggleTheme = useAppStore((s) => s.toggleTheme);
  const setCommandPaletteOpen = useAppStore((s) => s.setCommandPaletteOpen);
  const setOnboardingOpen = useAppStore((s) => s.setOnboardingOpen);
  const notifications = useAppStore((s) => s.notifications);
  const markAllNotificationsRead = useAppStore((s) => s.markAllNotificationsRead);
  const runtimeMode = useAppStore((s) => s.runtimeMode);

  const [notifOpen, setNotifOpen] = useState(false);
  const notifBtnRef = useRef<HTMLButtonElement>(null);

  const unreadCount = notifications.filter((n) => !n.read).length;

  return (
    <header
      className="h-[52px] flex-none flex items-center gap-2.5 px-5 border-b select-none"
      style={{ borderColor: 'var(--bd)', background: 'var(--bg)' }}
    >
      {/* Breadcrumbs */}
      <div className="flex items-center gap-2 text-[13px]">
        <span style={{ color: 'var(--mu)' }}>SubForge</span>
        <span style={{ color: 'var(--fa)' }}>/</span>
        <span className="font-medium">{VIEW_TITLES[activeView]}</span>
        {runtimeMode !== 'demo' && (
          <span className="sf-tag sf-tag-ok ml-1">
            {runtimeMode === 'tauri' ? 'Desktop Core' : 'Local Engine'}
          </span>
        )}
      </div>

      {/* Command Palette Trigger */}
      <button
        type="button"
        className="ml-auto flex items-center gap-2 h-8 w-[300px] px-3 rounded-[9px] border text-[12.5px] transition-colors hover:border-[var(--bd2)] cursor-pointer"
        style={{ background: 'var(--s2)', borderColor: 'var(--bd)', color: 'var(--mu)' }}
        onClick={() => setCommandPaletteOpen(true)}
      >
        <Search size={15} />
        <span>搜索项目、命令、设置…</span>
        <span className="ml-auto flex gap-1">
          <span className="sf-kbd">Ctrl</span>
          <span className="sf-kbd">K</span>
        </span>
      </button>

      {/* Onboarding Replay */}
      <button
        type="button"
        className="sf-ib"
        title="重新打开新手引导"
        aria-label="重新打开新手引导"
        onClick={() => setOnboardingOpen(true)}
      >
        <Sparkles size={16} />
      </button>

      {/* Theme Toggle */}
      <button
        type="button"
        className="sf-ib"
        title={resolvedTheme === 'dark' ? '切换浅色主题' : '切换深色主题'}
        aria-label="切换深浅色主题"
        onClick={toggleTheme}
      >
        {resolvedTheme === 'dark' ? <Sun size={16} /> : <Moon size={16} />}
      </button>

      {/* Notifications */}
      <button
        ref={notifBtnRef}
        type="button"
        className="sf-ib relative"
        title="通知"
        aria-label="通知"
        onClick={() => setNotifOpen((v) => !v)}
      >
        <Bell size={16} />
        {unreadCount > 0 && (
          <span
            className="absolute top-1.5 right-1.5 w-1.5 h-1.5 rounded-full"
            style={{ background: 'var(--ac)' }}
          />
        )}
      </button>

      <AnchoredPopover
        open={notifOpen}
        anchorRef={notifBtnRef}
        onClose={() => setNotifOpen(false)}
        placement="bottom-end"
        width={340}
        className="overflow-hidden"
      >
        <div
          className="flex items-center px-4 h-11 border-b"
          style={{ borderColor: 'var(--bd)' }}
        >
          <span className="font-semibold text-[13px]">通知</span>
          {unreadCount > 0 && (
            <span className="sf-tag sf-tag-ac ml-2 sf-mono">{unreadCount} 未读</span>
          )}
          <button
            type="button"
            className="sf-btn sf-btn-quiet h-7 text-[12px] ml-auto px-2"
            onClick={markAllNotificationsRead}
          >
            <CheckCheck size={13} />
            全部已读
          </button>
        </div>
        <div className="max-h-[320px] overflow-y-auto divide-y" style={{ borderColor: 'var(--bd)' }}>
          {notifications.map((n) => (
            <div
              key={n.id}
              className="px-4 py-3 flex gap-2.5 items-start"
              style={{ background: n.read ? 'transparent' : 'var(--s2)' }}
            >
              <span
                className="w-2 h-2 rounded-full mt-1.5 flex-none"
                style={{
                  background:
                    n.tone === 'ok'
                      ? 'var(--ok)'
                      : n.tone === 'wa'
                        ? 'var(--wa)'
                        : 'var(--ac)',
                }}
              />
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <span className="font-medium text-[12.5px] truncate">{n.title}</span>
                  <span className="text-[11px] ml-auto flex-none" style={{ color: 'var(--fa)' }}>
                    {n.time}
                  </span>
                </div>
                <p className="text-[12px] mt-0.5 leading-relaxed" style={{ color: 'var(--mu)' }}>
                  {n.body}
                </p>
              </div>
            </div>
          ))}
        </div>
      </AnchoredPopover>
    </header>
  );
}
