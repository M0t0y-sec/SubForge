import { useEffect, useState } from 'react';
import { Download, FolderOpen, FolderPlus, Sparkles, X } from 'lucide-react';
import { useAppStore } from '../store/useAppStore';
import { bridge } from '../lib/bridge';
import type { AppSettings, ThemeMode } from '../types/subforge';

export function SettingsView() {
  const settings = useAppStore((s) => s.settings);
  const updateSettings = useAppStore((s) => s.updateSettings);
  const addExtraModelDir = useAppStore((s) => s.addExtraModelDir);
  const removeExtraModelDir = useAppStore((s) => s.removeExtraModelDir);
  const validateWhisperCli = useAppStore((s) => s.validateWhisperCli);
  const rescanModels = useAppStore((s) => s.rescanModels);
  const setTheme = useAppStore((s) => s.setTheme);
  const setOnboardingOpen = useAppStore((s) => s.setOnboardingOpen);
  const showToast = useAppStore((s) => s.showToast);

  const [exportingDiag, setExportingDiag] = useState(false);
  const [cliDraft, setCliDraft] = useState(settings.whisperCliPath ?? '');
  const [ollamaDraft, setOllamaDraft] = useState(settings.ollamaBaseUrl ?? 'http://127.0.0.1:11434');
  const [dirDraft, setDirDraft] = useState('');

  useEffect(() => {
    setCliDraft(settings.whisperCliPath ?? '');
  }, [settings.whisperCliPath]);

  useEffect(() => {
    setOllamaDraft(settings.ollamaBaseUrl ?? 'http://127.0.0.1:11434');
  }, [settings.ollamaBaseUrl]);

  const toggle = async (key: keyof AppSettings, value: boolean, label?: string) => {
    await updateSettings({ [key]: value });
    if (label) {
      showToast(`${label}已${value ? '开启' : '关闭'}`, 'ac');
    }
  };

  const handleExportDiagnostics = async () => {
    setExportingDiag(true);
    try {
      const res = await bridge.exportDiagnostics();
      showToast(`${res.message}（${res.sizeKb} KB）`, 'ok');
    } finally {
      setExportingDiag(false);
    }
  };

  return (
    <div className="h-full overflow-y-auto">
      <div className="max-w-[760px] mx-auto px-10 pt-8 pb-14">
        <div className="flex items-end justify-between mb-5">
          <div>
            <h1 className="text-[22px] font-semibold tracking-[-0.01em]">设置</h1>
            <p className="mt-1 text-[12.5px]" style={{ color: 'var(--mu)' }}>
              所有修改即时生效，无需手动点击保存。
            </p>
          </div>
          <button
            type="button"
            className="sf-btn sf-btn-ghost h-8 text-[12px]"
            onClick={() => setOnboardingOpen(true)}
          >
            <Sparkles size={13} />
            重新运行引导向导
          </button>
        </div>

        <div className="flex flex-col gap-5">
          {/* Group 1: General */}
          <section>
            <div className="text-[12px] font-medium mb-2 px-1" style={{ color: 'var(--mu)' }}>
              常规
            </div>
            <div className="sf-card overflow-hidden divide-y" style={{ borderColor: 'var(--bd)' }}>
              <div className="flex items-center gap-4 px-4 min-h-[54px] py-2.5">
                <div className="flex-1">
                  <div className="font-medium">外观主题</div>
                  <div className="text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                    默认深色，也可选择浅色或跟随操作系统
                  </div>
                </div>
                <div className="sf-seg">
                  {(
                    [
                      ['dark', '深色'],
                      ['light', '浅色'],
                      ['system', '跟随系统'],
                    ] as Array<[ThemeMode, string]>
                  ).map(([id, label]) => (
                    <button
                      key={id}
                      type="button"
                      className={settings.theme === id ? 'active' : ''}
                      onClick={() => setTheme(id)}
                    >
                      {label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="flex items-center gap-4 px-4 min-h-[54px] py-2.5">
                <div className="flex-1">
                  <div className="font-medium">界面语言</div>
                  <div className="text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                    支持简中 / 繁中 / English / 日本語
                  </div>
                </div>
                <select
                  value={settings.uiLanguage}
                  onChange={(e) =>
                    void updateSettings({
                      uiLanguage: e.target.value as AppSettings['uiLanguage'],
                    })
                  }
                  className="sf-input h-8 text-[12.5px] cursor-pointer"
                >
                  <option value="zh-CN" style={{ background: 'var(--s1)' }}>简体中文</option>
                  <option value="zh-TW" style={{ background: 'var(--s1)' }}>繁體中文</option>
                  <option value="en-US" style={{ background: 'var(--s1)' }}>English</option>
                  <option value="ja-JP" style={{ background: 'var(--s1)' }}>日本語</option>
                </select>
              </div>

              <div className="flex items-center gap-4 px-4 min-h-[54px] py-2.5">
                <div className="flex-1">
                  <div className="font-medium">默认输出目录</div>
                  <div className="text-[12px] mt-0.5 sf-mono" style={{ color: 'var(--mu)' }}>
                    {settings.defaultOutputDir}
                  </div>
                </div>
                <button
                  type="button"
                  className="sf-btn sf-btn-ghost h-8 text-[12px]"
                  onClick={() =>
                    void updateSettings({
                      defaultOutputDir:
                        settings.defaultOutputDir === '与视频相同目录'
                          ? 'D:\\Videos\\Subtitles'
                          : '与视频相同目录',
                    })
                  }
                >
                  <FolderOpen size={13} />
                  切换目录
                </button>
              </div>

              <div className="flex items-center gap-4 px-4 min-h-[54px] py-2.5">
                <div className="flex-1">
                  <div className="font-medium">字幕文件命名</div>
                  <div className="text-[12px] mt-0.5 sf-mono" style={{ color: 'var(--mu)' }}>
                    {settings.subtitleNamingTemplate} — 播放器可自动加载
                  </div>
                </div>
                <span className="sf-tag sf-tag-ok">自动旁挂</span>
              </div>
            </div>
          </section>

          {/* Group 2: Processing */}
          <section>
            <div className="text-[12px] font-medium mb-2 px-1" style={{ color: 'var(--mu)' }}>
              处理
            </div>
            <div className="sf-card overflow-hidden divide-y" style={{ borderColor: 'var(--bd)' }}>
              <div className="flex items-center gap-4 px-4 min-h-[52px] py-2.5">
                <div className="flex-1">
                  <div className="font-medium">流式处理（识别与翻译同时进行）</div>
                  <div className="text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                    首条字幕 5 秒内出现，总耗时接近最慢单阶段
                  </div>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={settings.streamingPipeline}
                  className="sf-switch"
                  onClick={() => void toggle('streamingPipeline', !settings.streamingPipeline, '流式处理')}
                />
              </div>

              <div className="flex items-center gap-4 px-4 min-h-[52px] py-2.5">
                <div className="flex-1">
                  <div className="font-medium">自动检测并修复 Whisper 幻觉</div>
                  <div className="text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                    命中重复 n-gram 或异常压缩比时自动升温重解码
                  </div>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={settings.autoHallucinationFix}
                  className="sf-switch"
                  onClick={() => void toggle('autoHallucinationFix', !settings.autoHallucinationFix, '幻觉自动修复')}
                />
              </div>

              <div className="flex items-center gap-4 px-4 min-h-[52px] py-2.5">
                <div className="flex-1">
                  <div className="font-medium">显存不足时自动降级</div>
                  <div className="text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                    OOM 时自动按减小 batch → INT8 → CPU 顺序降级，任务不中断
                  </div>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={settings.autoVramFallback}
                  className="sf-switch"
                  onClick={() => void toggle('autoVramFallback', !settings.autoVramFallback, '显存自动降级')}
                />
              </div>

              <div className="flex items-center gap-4 px-4 min-h-[54px] py-2.5">
                <div className="flex-1">
                  <div className="font-medium">单任务费用上限</div>
                  <div className="text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                    超出预算时自动暂停并弹窗询问
                  </div>
                </div>
                <div className="flex items-center gap-1.5 sf-mono">
                  <span style={{ color: 'var(--mu)' }}>¥</span>
                  <input
                    type="number"
                    min={0.5}
                    max={100}
                    step={0.5}
                    value={settings.perJobCostLimitRmb}
                    onChange={(e) => {
                      const val = parseFloat(e.target.value);
                      if (!Number.isNaN(val) && val > 0) {
                        void updateSettings({ perJobCostLimitRmb: val });
                      }
                    }}
                    className="sf-input w-20 h-8 text-right sf-mono"
                  />
                </div>
              </div>
            </div>
          </section>

          {/* Group 2.5: Local Models & Engines */}
          <section>
            <div className="text-[12px] font-medium mb-2 px-1" style={{ color: 'var(--mu)' }}>
              本地模型与推理引擎
            </div>
            <div className="sf-card overflow-hidden divide-y" style={{ borderColor: 'var(--bd)' }}>
              <div className="px-4 py-3">
                <div className="flex items-center justify-between gap-3">
                  <div>
                    <div className="font-medium">外部模型目录</div>
                    <div className="text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                      自动扫描其中的 Whisper `.bin`、GGUF 与 Ollama manifests
                    </div>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <input
                      value={dirDraft}
                      onChange={(e) => setDirDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' && dirDraft.trim()) {
                          void addExtraModelDir(dirDraft.trim());
                          setDirDraft('');
                        }
                      }}
                      placeholder="D:\ai\models"
                      className="sf-input h-8 w-[180px] text-[12px] sf-mono"
                    />
                    <button
                      type="button"
                      className="sf-btn sf-btn-ghost h-8 text-[12px]"
                      onClick={async () => {
                        if (dirDraft.trim()) {
                          await addExtraModelDir(dirDraft.trim());
                          setDirDraft('');
                        } else if (bridge.getRuntimeMode() === 'tauri') {
                          const res = await bridge.pickDirectory();
                          if (res.path) await addExtraModelDir(res.path);
                        }
                      }}
                    >
                      <FolderPlus size={13} />
                      添加
                    </button>
                  </div>
                </div>
                {(settings.extraModelDirs ?? []).length > 0 && (
                  <div className="flex flex-wrap gap-1.5 mt-2.5">
                    {(settings.extraModelDirs ?? []).map((dir) => (
                      <span
                        key={dir}
                        className="inline-flex items-center gap-1.5 h-7 px-2.5 rounded-lg border text-[12px] sf-mono"
                        style={{ background: 'var(--s2)', borderColor: 'var(--bd)' }}
                      >
                        {dir}
                        <button
                          type="button"
                          className="opacity-60 hover:opacity-100 cursor-pointer"
                          aria-label={`移除目录 ${dir}`}
                          onClick={() => void removeExtraModelDir(dir)}
                        >
                          <X size={12} />
                        </button>
                      </span>
                    ))}
                  </div>
                )}
              </div>

              <div className="flex items-center gap-3 px-4 min-h-[54px] py-2.5">
                <div className="min-w-0 flex-1">
                  <div className="font-medium">whisper-cli.exe 路径</div>
                  <div className="text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                    指定 whisper.cpp 命令行程序（需控制台 CUI 版本）
                  </div>
                </div>
                <input
                  value={cliDraft}
                  onChange={(e) => setCliDraft(e.target.value)}
                  onBlur={() => {
                    if (cliDraft.trim() !== (settings.whisperCliPath ?? '')) {
                      void updateSettings({ whisperCliPath: cliDraft.trim() });
                    }
                  }}
                  placeholder="自动搜索 PATH"
                  className="sf-input h-8 w-[220px] text-[12px] sf-mono"
                />
                <button
                  type="button"
                  className="sf-btn sf-btn-ghost h-8 text-[12px]"
                  onClick={async () => {
                    const res = await bridge.pickExecutableFile();
                    if (res.path) {
                      setCliDraft(res.path);
                      await updateSettings({ whisperCliPath: res.path });
                      await validateWhisperCli(res.path);
                    }
                  }}
                >
                  浏览
                </button>
                <button
                  type="button"
                  className="sf-btn sf-btn-ghost h-8 text-[12px]"
                  onClick={async () => {
                    await updateSettings({ whisperCliPath: cliDraft.trim() });
                    await validateWhisperCli(cliDraft.trim());
                  }}
                >
                  检测
                </button>
              </div>

              <div className="flex items-center gap-3 px-4 min-h-[54px] py-2.5">
                <div className="min-w-0 flex-1">
                  <div className="font-medium">Ollama 服务地址</div>
                  <div className="text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                    用于自动发现和调用本地 Ollama 翻译模型（如 Hy-MT2）
                  </div>
                </div>
                <input
                  value={ollamaDraft}
                  onChange={(e) => setOllamaDraft(e.target.value)}
                  onBlur={async () => {
                    const clean = ollamaDraft.trim() || 'http://127.0.0.1:11434';
                    setOllamaDraft(clean);
                    if (clean !== settings.ollamaBaseUrl) {
                      await updateSettings({ ollamaBaseUrl: clean });
                      await rescanModels();
                    }
                  }}
                  className="sf-input h-8 w-[220px] text-[12px] sf-mono"
                />
              </div>
            </div>
          </section>

          {/* Group 3: Player Integration */}
          <section>
            <div className="text-[12px] font-medium mb-2 px-1" style={{ color: 'var(--mu)' }}>
              播放器集成
            </div>
            <div className="sf-card overflow-hidden divide-y" style={{ borderColor: 'var(--bd)' }}>
              <div className="flex items-center gap-4 px-4 min-h-[54px] py-2.5">
                <div className="flex-1">
                  <div className="flex items-center gap-2">
                    <span className="font-medium">mpv 边看边译插件</span>
                    <span className={`sf-tag ${settings.mpvPluginEnabled ? 'sf-tag-ok' : 'sf-tag-mu'}`}>
                      {settings.mpvPluginEnabled ? '已连接' : '已停用'}
                    </span>
                  </div>
                  <div className="text-[12px] mt-0.5 sf-mono" style={{ color: 'var(--mu)' }}>
                    本地服务端口 · {settings.mpvServerEndpoint}
                  </div>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={settings.mpvPluginEnabled}
                  className="sf-switch"
                  onClick={() => void toggle('mpvPluginEnabled', !settings.mpvPluginEnabled, 'mpv 插件服务')}
                />
              </div>

              <div className="flex items-center gap-4 px-4 min-h-[54px] py-2.5">
                <div className="flex-1">
                  <div className="flex items-center gap-2">
                    <span className="font-medium">PotPlayer 扩展</span>
                    <span className={`sf-tag ${settings.potPlayerPluginInstalled ? 'sf-tag-ok' : 'sf-tag-mu'}`}>
                      {settings.potPlayerPluginInstalled ? '已安装' : '未安装'}
                    </span>
                  </div>
                  <div className="text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                    支持实时字幕热重载与拖动进度条优先调度
                  </div>
                </div>
                <button
                  type="button"
                  className="sf-btn sf-btn-ghost h-8 text-[12px]"
                  onClick={() => {
                    const next = !settings.potPlayerPluginInstalled;
                    void updateSettings({ potPlayerPluginInstalled: next });
                    showToast(next ? '已安装 PotPlayer 扩展脚本' : '已卸载 PotPlayer 扩展', 'ok');
                  }}
                >
                  {settings.potPlayerPluginInstalled ? '卸载' : '一键安装'}
                </button>
              </div>

              <div className="flex items-center gap-4 px-4 min-h-[54px] py-2.5">
                <div className="flex-1">
                  <div className="font-medium">监控文件夹，自动生成字幕</div>
                  <div className="text-[12px] mt-0.5 sf-mono" style={{ color: 'var(--mu)' }}>
                    {settings.watchFolderPath}
                  </div>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={settings.watchFolderEnabled}
                  className="sf-switch"
                  onClick={() => void toggle('watchFolderEnabled', !settings.watchFolderEnabled, '文件夹自动监控')}
                />
              </div>
            </div>
          </section>

          {/* Group 4: Privacy & Diagnostics */}
          <section>
            <div className="text-[12px] font-medium mb-2 px-1" style={{ color: 'var(--mu)' }}>
              隐私与诊断
            </div>
            <div className="sf-card overflow-hidden divide-y" style={{ borderColor: 'var(--bd)' }}>
              <div className="flex items-center gap-4 px-4 min-h-[52px] py-2.5">
                <div className="flex-1">
                  <div className="font-medium">本地优先：能离线完成的步骤不上传</div>
                  <div className="text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                    音频提取、VAD 与语音识别全部在本地执行
                  </div>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={settings.localFirstMode}
                  className="sf-switch"
                  onClick={() =>
                    void updateSettings({
                      localFirstMode: !settings.localFirstMode,
                      userMode: !settings.localFirstMode ? 'local_first' : 'cloud_boost',
                    })
                  }
                />
              </div>

              <div className="flex items-center gap-4 px-4 min-h-[52px] py-2.5">
                <div className="flex-1">
                  <div className="font-medium">发送匿名崩溃报告</div>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={settings.sendAnonymousCrashReports}
                  className="sf-switch"
                  onClick={() =>
                    void toggle('sendAnonymousCrashReports', !settings.sendAnonymousCrashReports)
                  }
                />
              </div>

              <div className="flex items-center gap-4 px-4 min-h-[54px] py-2.5">
                <div className="flex-1">
                  <div className="font-medium">一键导出诊断包</div>
                  <div className="text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                    包含结构化日志与硬件信息，已自动脱敏，不含 API 密钥与音频内容
                  </div>
                </div>
                <button
                  type="button"
                  className="sf-btn sf-btn-ghost h-8 text-[12px]"
                  disabled={exportingDiag}
                  onClick={() => void handleExportDiagnostics()}
                >
                  <Download size={13} />
                  {exportingDiag ? '打包中…' : '导出诊断包'}
                </button>
              </div>
            </div>
          </section>
        </div>
      </div>
    </div>
  );
}
