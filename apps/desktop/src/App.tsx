import { useEffect } from 'react';
import { Sidebar } from './components/Sidebar';
import { Topbar } from './components/Topbar';
import { CommandPalette } from './components/CommandPalette';
import { OnboardingModal } from './components/OnboardingModal';
import { Toast } from './components/Toast';
import { HomeView } from './views/HomeView';
import { TasksView } from './views/TasksView';
import { EditorView } from './views/EditorView';
import { ModelsView } from './views/ModelsView';
import { GlossaryView } from './views/GlossaryView';
import { SettingsView } from './views/SettingsView';
import { useAppStore } from './store/useAppStore';

export function App() {
  const activeView = useAppStore((s) => s.activeView);
  const resolvedTheme = useAppStore((s) => s.resolvedTheme);
  const themeSetting = useAppStore((s) => s.settings.theme);
  const bootstrap = useAppStore((s) => s.bootstrap);
  const setCommandPaletteOpen = useAppStore((s) => s.setCommandPaletteOpen);
  const setTheme = useAppStore((s) => s.setTheme);

  // Bootstrap data & event stream (StrictMode-safe)
  useEffect(() => {
    let cancelled = false;
    let cleanup: (() => void) | undefined;
    void bootstrap().then((fn) => {
      if (cancelled) {
        fn();
      } else {
        cleanup = fn;
      }
    });
    return () => {
      cancelled = true;
      cleanup?.();
    };
  }, [bootstrap]);

  // Listen to OS system theme changes when theme === 'system'
  useEffect(() => {
    if (themeSetting !== 'system' || typeof window === 'undefined' || !window.matchMedia) return;
    const mq = window.matchMedia('(prefers-color-scheme: light)');
    const onChange = () => setTheme('system');
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, [themeSetting, setTheme]);

  // Global Ctrl+K shortcut
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setCommandPaletteOpen(true);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [setCommandPaletteOpen]);

  return (
    <div
      className="flex h-screen min-h-[680px] min-w-[1100px] overflow-hidden"
      data-theme={resolvedTheme}
      style={{ background: 'var(--bg)', color: 'var(--tx)' }}
    >
      <Sidebar />

      <main className="flex-1 flex flex-col min-w-0">
        <Topbar />
        <div className="flex-1 min-h-0 relative">
          {activeView === 'home' && <HomeView />}
          {activeView === 'tasks' && <TasksView />}
          {activeView === 'editor' && <EditorView />}
          {activeView === 'models' && <ModelsView />}
          {activeView === 'glossary' && <GlossaryView />}
          {activeView === 'settings' && <SettingsView />}
        </div>
      </main>

      <CommandPalette />
      <OnboardingModal />
      <Toast />
    </div>
  );
}
export default App;
