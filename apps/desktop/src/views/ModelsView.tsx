import { useEffect, useState } from 'react';
import {
  Activity,
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  Check,
  Download,
  FolderOpen,
  FolderPlus,
  KeyRound,
  Loader2,
  RefreshCw,
  Server,
  ShieldCheck,
  Sparkles,
  Terminal,
  Trash2,
  X,
} from 'lucide-react';
import { useAppStore } from '../store/useAppStore';
import { bridge } from '../lib/bridge';
import type { CloudProvider } from '../types/subforge';

const MIRRORS: Array<{ id: 'hf-mirror' | 'modelscope' | 'huggingface'; label: string }> = [
  { id: 'hf-mirror', label: 'hf-mirror（国内加速）' },
  { id: 'modelscope', label: 'ModelScope 魔搭' },
  { id: 'huggingface', label: 'HuggingFace 官方' },
];

export function ModelsView() {
  const hardware = useAppStore((s) => s.hardware);
  const models = useAppStore((s) => s.models);
  const whisperCliCheck = useAppStore((s) => s.whisperCliCheck);
  const whisperCliInstalling = useAppStore((s) => s.whisperCliInstalling);
  const whisperCliInstallProgress = useAppStore((s) => s.whisperCliInstallProgress);
  const providers = useAppStore((s) => s.providers);
  const settings = useAppStore((s) => s.settings);
  const rescanModels = useAppStore((s) => s.rescanModels);
  const validateWhisperCli = useAppStore((s) => s.validateWhisperCli);
  const installWhisperCli = useAppStore((s) => s.installWhisperCli);
  const addExtraModelDir = useAppStore((s) => s.addExtraModelDir);
  const removeExtraModelDir = useAppStore((s) => s.removeExtraModelDir);
  const downloadModel = useAppStore((s) => s.downloadModel);
  const deleteModel = useAppStore((s) => s.deleteModel);
  const setDefaultModel = useAppStore((s) => s.setDefaultModel);
  const applyHardwareRecommendation = useAppStore((s) => s.applyHardwareRecommendation);
  const saveProvider = useAppStore((s) => s.saveProvider);
  const testProvider = useAppStore((s) => s.testProvider);
  const moveFailoverPriority = useAppStore((s) => s.moveFailoverPriority);
  const updateSettings = useAppStore((s) => s.updateSettings);

  const [tab, setTab] = useState<'local' | 'cloud'>('local');
  const [testingId, setTestingId] = useState<string | null>(null);
  const [rescanning, setRescanning] = useState(false);
  const [checkingCli, setCheckingCli] = useState(false);
  const [addingDir, setAddingDir] = useState(false);
  const [dirDraft, setDirDraft] = useState('');
  const [cliDraft, setCliDraft] = useState(settings.whisperCliPath ?? '');
  const [ollamaDraft, setOllamaDraft] = useState(settings.ollamaBaseUrl ?? 'http://127.0.0.1:11434');
  const [editingProvider, setEditingProvider] = useState<CloudProvider | null>(null);
  const [apiKeyDraft, setApiKeyDraft] = useState('');
  const [modelDraft, setModelDraft] = useState('');
  const [baseUrlDraft, setBaseUrlDraft] = useState('');

  useEffect(() => {
    setCliDraft(settings.whisperCliPath ?? '');
  }, [settings.whisperCliPath]);

  useEffect(() => {
    setOllamaDraft(settings.ollamaBaseUrl ?? 'http://127.0.0.1:11434');
  }, [settings.ollamaBaseUrl]);

  const handleBrowseModelDir = async () => {
    if (bridge.getRuntimeMode() === 'tauri') {
      const res = await bridge.pickDirectory();
      if (res.path) {
        await addExtraModelDir(res.path);
      }
    } else {
      setAddingDir(true);
    }
  };

  const handleConfirmManualDir = async () => {
    if (!dirDraft.trim()) return;
    await addExtraModelDir(dirDraft.trim());
    setDirDraft('');
    setAddingDir(false);
  };

  const handleRescan = async () => {
    setRescanning(true);
    try {
      await rescanModels();
    } finally {
      setRescanning(false);
    }
  };

  const handleBrowseWhisperCli = async () => {
    const res = await bridge.pickExecutableFile();
    if (res.path) {
      setCliDraft(res.path);
      await updateSettings({ whisperCliPath: res.path });
      setCheckingCli(true);
      try {
        await validateWhisperCli(res.path);
      } finally {
        setCheckingCli(false);
      }
    }
  };

  const handleValidateWhisperCli = async () => {
    const target = cliDraft.trim();
    if (target !== (settings.whisperCliPath ?? '')) {
      await updateSettings({ whisperCliPath: target });
    }
    setCheckingCli(true);
    try {
      await validateWhisperCli(target);
    } finally {
      setCheckingCli(false);
    }
  };

  const handleCommitOllamaUrl = async () => {
    const clean = ollamaDraft.trim() || 'http://127.0.0.1:11434';
    setOllamaDraft(clean);
    if (clean !== settings.ollamaBaseUrl) {
      await updateSettings({ ollamaBaseUrl: clean });
      await handleRescan();
    }
  };

  const openProviderModal = (prov: CloudProvider) => {
    setEditingProvider(prov);
    setApiKeyDraft('');
    setModelDraft(prov.model);
    setBaseUrlDraft(prov.baseUrl ?? '');
  };

  const handleSaveProvider = async () => {
    if (!editingProvider) return;
    await saveProvider(editingProvider.id, {
      apiKey: apiKeyDraft.trim() || undefined,
      model: modelDraft.trim() || editingProvider.model,
      baseUrl: baseUrlDraft.trim() || editingProvider.baseUrl || undefined,
      enabled: true,
    });
    setEditingProvider(null);
  };

  const handleTest = async (id: string) => {
    setTestingId(id);
    try {
      await testProvider(id);
    } finally {
      setTestingId(null);
    }
  };

  return (
    <div className="h-full overflow-y-auto">
      <div className="max-w-[1040px] mx-auto px-10 pt-8 pb-14">
        {/* Header */}
        <div className="flex items-end gap-4 mb-5">
          <div>
            <h1 className="text-[22px] font-semibold tracking-[-0.01em]">模型与服务</h1>
            <p className="mt-1" style={{ color: 'var(--mu)' }}>
              本地模型完全离线、免费；云端服务更快、更准。两者可以组成故障转移链。
            </p>
          </div>
          <div className="sf-seg ml-auto">
            <button
              type="button"
              className={tab === 'local' ? 'active' : ''}
              onClick={() => setTab('local')}
            >
              本地模型
            </button>
            <button
              type="button"
              className={tab === 'cloud' ? 'active' : ''}
              onClick={() => setTab('cloud')}
            >
              云端服务
            </button>
          </div>
        </div>

        {/* Hardware Recommendation Banner */}
        <div
          className="sf-card p-4 flex items-center gap-4 mb-4"
          style={{
            background: 'linear-gradient(90deg, var(--acs), transparent 60%), var(--s1)',
          }}
        >
          <div
            className="w-10 h-10 rounded-xl grid place-items-center flex-none"
            style={{ background: 'var(--acs)', color: 'var(--ac2)' }}
          >
            <Sparkles size={20} />
          </div>
          <div className="min-w-0">
            <div className="font-semibold">已为你的硬件选好推荐配置</div>
            <div className="text-[12.5px] mt-0.5 leading-relaxed" style={{ color: 'var(--mu)' }}>
              {hardware.summary}
            </div>
          </div>
          <button
            type="button"
            className="sf-btn sf-btn-ghost ml-auto flex-none"
            onClick={() => void applyHardwareRecommendation()}
          >
            一键应用
          </button>
        </div>

        {/* Local Models Tab */}
        {tab === 'local' ? (
          <>
            {/* Custom Model Directories & Local Engines Card */}
            <div className="sf-card p-4 mb-4 flex flex-col gap-3.5">
              <div className="flex items-center gap-2">
                <span className="font-semibold text-[13.5px]">本地模型目录与推理引擎</span>
                <span className="text-[12px]" style={{ color: 'var(--mu)' }}>
                  自动扫描本地 Whisper `.bin`、GGUF 与 Ollama 模型
                </span>
                <button
                  type="button"
                  className="sf-btn sf-btn-ghost h-7 text-[12px] ml-auto"
                  disabled={rescanning}
                  onClick={() => void handleRescan()}
                >
                  <RefreshCw size={13} className={rescanning ? 'animate-spin' : ''} />
                  {rescanning ? '扫描中…' : '重新扫描'}
                </button>
              </div>

              {/* Extra Model Directories */}
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-[12px] w-[112px] flex-none" style={{ color: 'var(--mu)' }}>
                  外部模型目录
                </span>
                <div className="flex-1 flex flex-wrap items-center gap-1.5 min-w-0">
                  {(settings.extraModelDirs ?? []).map((dir) => (
                    <span
                      key={dir}
                      className="inline-flex items-center gap-1.5 h-7 px-2.5 rounded-lg border text-[12px] sf-mono"
                      style={{ background: 'var(--s2)', borderColor: 'var(--bd)' }}
                    >
                      <FolderOpen size={12} style={{ color: 'var(--ac2)' }} />
                      <span className="max-w-[260px] truncate" title={dir}>
                        {dir}
                      </span>
                      <button
                        type="button"
                        className="ml-0.5 opacity-60 hover:opacity-100 cursor-pointer"
                        aria-label={`移除目录 ${dir}`}
                        onClick={() => void removeExtraModelDir(dir)}
                      >
                        <X size={12} />
                      </button>
                    </span>
                  ))}

                  {addingDir ? (
                    <div className="inline-flex items-center gap-1.5">
                      <input
                        autoFocus
                        value={dirDraft}
                        onChange={(e) => setDirDraft(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === 'Enter') void handleConfirmManualDir();
                          if (e.key === 'Escape') setAddingDir(false);
                        }}
                        placeholder="输入路径，例如 D:\ai\models"
                        className="sf-input h-7 w-[220px] text-[12px] sf-mono"
                      />
                      <button
                        type="button"
                        className="sf-btn sf-btn-primary h-7 text-[12px] px-2.5"
                        onClick={() => void handleConfirmManualDir()}
                      >
                        添加
                      </button>
                      <button
                        type="button"
                        className="sf-ib w-7 h-7"
                        onClick={() => setAddingDir(false)}
                      >
                        <X size={13} />
                      </button>
                    </div>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="sf-btn sf-btn-ghost h-7 text-[12px] px-2.5"
                        onClick={() => void handleBrowseModelDir()}
                      >
                        <FolderPlus size={13} />
                        添加目录
                      </button>
                      {bridge.getRuntimeMode() === 'tauri' && (
                        <button
                          type="button"
                          className="sf-btn sf-btn-quiet h-7 text-[11.5px] px-2"
                          onClick={() => setAddingDir(true)}
                        >
                          手动输入
                        </button>
                      )}
                    </>
                  )}
                </div>
              </div>

              {/* whisper-cli.exe Path + Validation */}
              <div className="flex flex-col gap-1.5">
                <div className="flex items-center gap-2">
                  <span
                    className="text-[12px] w-[112px] flex-none flex items-center gap-1.5"
                    style={{ color: 'var(--mu)' }}
                  >
                    <Terminal size={13} />
                    whisper-cli
                  </span>
                  <input
                    value={cliDraft}
                    onChange={(e) => setCliDraft(e.target.value)}
                    onBlur={() => {
                      if (cliDraft.trim() !== (settings.whisperCliPath ?? '')) {
                        void updateSettings({ whisperCliPath: cliDraft.trim() });
                      }
                    }}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') void handleValidateWhisperCli();
                    }}
                    placeholder="留空自动搜索 PATH，或指定 whisper-cli.exe（如 D:\ai\bin\whisper-cli.exe）"
                    className="sf-input h-8 flex-1 text-[12px] sf-mono"
                  />
                  <button
                    type="button"
                    className="sf-btn sf-btn-ghost h-8 text-[12px]"
                    onClick={() => void handleBrowseWhisperCli()}
                  >
                    浏览
                  </button>
                  <button
                    type="button"
                    className="sf-btn sf-btn-ghost h-8 text-[12px]"
                    disabled={checkingCli}
                    onClick={() => void handleValidateWhisperCli()}
                  >
                    {checkingCli ? '检测中…' : '检测'}
                  </button>
                  <button
                    type="button"
                    className="sf-btn sf-btn-primary h-8 text-[12px]"
                    disabled={whisperCliInstalling}
                    onClick={async () => {
                      const res = await installWhisperCli();
                      if (res.valid && res.path) {
                        setCliDraft(res.path);
                      }
                    }}
                  >
                    {whisperCliInstalling ? (
                      <>
                        <Loader2 size={13} className="animate-spin" />
                        安装中 {whisperCliInstallProgress}%
                      </>
                    ) : (
                      <>
                        <Download size={13} />
                        一键安装 whisper-cli
                      </>
                    )}
                  </button>
                </div>

                {whisperCliCheck && (
                  <div
                    className="ml-[120px] rounded-lg px-3 py-2 text-[12px] flex items-start gap-2 border"
                    style={{
                      background: whisperCliCheck.valid ? 'var(--oks)' : 'var(--was)',
                      borderColor: whisperCliCheck.valid
                        ? 'color-mix(in srgb, var(--ok) 30%, transparent)'
                        : 'color-mix(in srgb, var(--wa) 35%, transparent)',
                      color: whisperCliCheck.valid ? 'var(--ok)' : 'var(--wa)',
                    }}
                  >
                    {whisperCliCheck.valid ? (
                      <Check size={14} className="mt-0.5 flex-none" />
                    ) : (
                      <AlertTriangle size={14} className="mt-0.5 flex-none" />
                    )}
                    <div className="leading-relaxed">
                      <div>{whisperCliCheck.message}</div>
                      {!whisperCliCheck.valid && !whisperCliCheck.isConsoleCli && whisperCliCheck.exists && (
                        <div className="mt-0.5 opacity-90">
                          提示：AMD / NVIDIA 显卡推荐使用官方 whisper.cpp Vulkan 发行版中的{' '}
                          <span className="sf-mono font-medium">whisper-cli.exe</span>。
                        </div>
                      )}
                    </div>
                  </div>
                )}
              </div>

              {/* Ollama Base URL */}
              <div className="flex items-center gap-2">
                <span
                  className="text-[12px] w-[112px] flex-none flex items-center gap-1.5"
                  style={{ color: 'var(--mu)' }}
                >
                  <Server size={13} />
                  Ollama 地址
                </span>
                <input
                  value={ollamaDraft}
                  onChange={(e) => setOllamaDraft(e.target.value)}
                  onBlur={() => void handleCommitOllamaUrl()}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') void handleCommitOllamaUrl();
                  }}
                  placeholder="http://127.0.0.1:11434"
                  className="sf-input h-8 w-[260px] text-[12px] sf-mono"
                />
                <span className="text-[11.5px]" style={{ color: 'var(--mu)' }}>
                  自动发现已安装的本地 Ollama 翻译大模型（如 Hy-MT2、Sakura、Qwen）
                </span>
              </div>
            </div>

            <div className="flex items-center justify-between mb-3">
              <div className="text-[12.5px]" style={{ color: 'var(--mu)' }}>
                支持断点续传与 SHA256 校验，优先使用本地已扫描模型
              </div>
              <div className="flex items-center gap-2 text-[12px]">
                <span style={{ color: 'var(--mu)' }}>下载镜像源</span>
                <select
                  value={settings.preferredMirror}
                  onChange={(e) =>
                    void updateSettings({
                      preferredMirror: e.target.value as 'huggingface' | 'hf-mirror' | 'modelscope',
                    })
                  }
                  className="sf-input h-7 text-[12px] px-2 cursor-pointer"
                >
                  {MIRRORS.map((m) => (
                    <option key={m.id} value={m.id} style={{ background: 'var(--s1)' }}>
                      {m.label}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            <div className="grid grid-cols-2 gap-3">
              {models.map((m) => {
                const isOllama = m.source === 'ollama' || m.engine === 'ollama';
                return (
                  <div key={m.id} className="sf-card p-4 flex flex-col sf-fade-in">
                    <div className="flex items-center gap-1.5 flex-wrap">
                      <span className="text-[11.5px]" style={{ color: 'var(--mu)' }}>
                        {m.categoryLabel}
                      </span>
                      {isOllama && <span className="sf-tag sf-tag-ac">Ollama</span>}
                      {m.tags.map((t) => (
                        <span key={t.label} className={`sf-tag sf-tag-${t.tone}`}>
                          {t.label}
                        </span>
                      ))}
                    </div>

                    <div className="font-semibold text-[14.5px] mt-1.5">{m.name}</div>
                    <div className="text-[12.5px] mt-1 leading-relaxed" style={{ color: 'var(--mu)' }}>
                      {m.description}
                    </div>

                    {m.localPath && (
                      <div
                        className="text-[11px] sf-mono truncate mt-2 px-2 py-1 rounded-md"
                        style={{ background: 'var(--s2)', color: 'var(--mu)' }}
                        title={m.localPath}
                      >
                        {m.localPath}
                      </div>
                    )}

                    <div className="flex items-center gap-2.5 mt-auto pt-3.5 text-[12px] sf-mono" style={{ color: 'var(--mu)' }}>
                      <span>{m.sizeLabel}</span>
                      <span style={{ color: 'var(--fa)' }}>·</span>
                      <span>{m.speedLabel}</span>
                      <span style={{ color: 'var(--fa)' }}>·</span>
                      <span>{m.languagesLabel}</span>

                      <div className="ml-auto flex items-center gap-1.5">
                        {m.status === 'active' ? (
                          <span className="sf-tag sf-tag-ok h-7 px-2.5">
                            <Check size={13} />
                            使用中
                          </span>
                        ) : m.status === 'installed' ? (
                          <>
                            <button
                              type="button"
                              className="sf-btn sf-btn-ghost h-7 text-[12px]"
                              onClick={() => void setDefaultModel(m.id)}
                            >
                              设为默认
                            </button>
                            {!isOllama && m.source !== 'local_scan' && (
                              <button
                                type="button"
                                className="sf-ib w-7 h-7"
                                title="删除本地模型文件"
                                aria-label={`删除 ${m.name}`}
                                onClick={() => void deleteModel(m.id)}
                              >
                                <Trash2 size={14} />
                              </button>
                            )}
                          </>
                        ) : m.status === 'downloading' ? (
                          <div className="flex items-center gap-2 w-[148px]">
                            <div className="sf-bar flex-1">
                              <i style={{ width: `${m.downloadProgress}%` }} />
                            </div>
                            <span className="text-[11.5px] sf-mono">{m.downloadProgress}%</span>
                          </div>
                        ) : (
                          <button
                            type="button"
                            className="sf-btn sf-btn-ghost h-7 text-[12px]"
                            onClick={() => void downloadModel(m.id, settings.preferredMirror)}
                          >
                            <Download size={13} />
                            下载
                          </button>
                        )}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          </>
        ) : (
          /* Cloud Services Tab */
          <div className="sf-card overflow-hidden sf-fade-in">
            <div
              className="grid grid-cols-[1.6fr_0.9fr_110px_86px_145px_110px_54px] px-5 h-10 items-center text-[12px] border-b"
              style={{ borderColor: 'var(--bd)', color: 'var(--mu)' }}
            >
              <span>服务</span>
              <span>状态</span>
              <span>延迟</span>
              <span>本月</span>
              <span>故障转移</span>
              <span>操作</span>
              <span>启用</span>
            </div>

            {providers.map((p) => {
              const statusColor =
                p.status === 'healthy'
                  ? 'var(--ok)'
                  : p.status === 'rate_limited'
                    ? 'var(--wa)'
                    : p.status === 'error'
                      ? 'var(--er)'
                      : 'var(--fa)';
              const rankedCount = providers.filter((x) => x.failoverPriority !== null).length;

              return (
                <div
                  key={p.id}
                  className="grid grid-cols-[1.6fr_0.9fr_110px_86px_145px_110px_54px] px-5 h-[62px] items-center border-b"
                  style={{ borderColor: 'var(--bd)' }}
                >
                  <div className="flex items-center gap-3 min-w-0 pr-2">
                    <div
                      className="w-8 h-8 rounded-lg grid place-items-center text-white font-semibold text-[13px] flex-none"
                      style={{ background: p.brandColor }}
                    >
                      {p.name[0]}
                    </div>
                    <div className="min-w-0">
                      <div className="font-medium truncate">{p.name}</div>
                      <div className="text-[11.5px] sf-mono truncate" style={{ color: 'var(--mu)' }}>
                        {p.model}
                      </div>
                    </div>
                  </div>

                  <div className="flex items-center gap-1.5 text-[12.5px]">
                    <span className="w-1.5 h-1.5 rounded-full" style={{ background: statusColor }} />
                    <span>{p.statusLabel}</span>
                  </div>

                  <div className="flex items-center gap-1.5">
                    <span className="sf-mono text-[12.5px]" style={{ color: 'var(--mu)' }}>
                      {p.latencyMs !== null ? `${p.latencyMs} ms` : '—'}
                    </span>
                  </div>

                  <span className="sf-mono text-[12.5px]">
                    {p.hasApiKey ? `¥${p.monthlySpendRmb.toFixed(2)}` : '—'}
                  </span>

                  <div className="flex items-center gap-1">
                    {p.failoverPriority !== null ? (
                      <>
                        <span className="sf-tag sf-tag-ac">第 {p.failoverPriority} 优先</span>
                        <button
                          type="button"
                          className="sf-ib w-6 h-6"
                          title="提升优先级"
                          disabled={p.failoverPriority <= 1}
                          style={{ opacity: p.failoverPriority <= 1 ? 0.3 : 1 }}
                          onClick={() => void moveFailoverPriority(p.id, 'up')}
                        >
                          <ArrowUp size={12} />
                        </button>
                        <button
                          type="button"
                          className="sf-ib w-6 h-6"
                          title="降低优先级"
                          disabled={p.failoverPriority >= rankedCount}
                          style={{ opacity: p.failoverPriority >= rankedCount ? 0.3 : 1 }}
                          onClick={() => void moveFailoverPriority(p.id, 'down')}
                        >
                          <ArrowDown size={12} />
                        </button>
                      </>
                    ) : (
                      <span style={{ color: 'var(--fa)' }}>—</span>
                    )}
                  </div>

                  <div className="flex items-center gap-1">
                    <button
                      type="button"
                      className="sf-ib w-7 h-7"
                      title="测试连接延迟"
                      aria-label={`测试 ${p.name}`}
                      onClick={() => void handleTest(p.id)}
                    >
                      <Activity
                        size={14}
                        className={testingId === p.id ? 'animate-pulse' : ''}
                        style={{ color: testingId === p.id ? 'var(--ac2)' : undefined }}
                      />
                    </button>
                    <button
                      type="button"
                      className="sf-btn sf-btn-ghost h-7 px-2 text-[11.5px]"
                      onClick={() => openProviderModal(p)}
                    >
                      <KeyRound size={12} />
                      密钥
                    </button>
                  </div>

                  <button
                    type="button"
                    role="switch"
                    aria-checked={p.enabled}
                    aria-label={`启用 ${p.name}`}
                    className="sf-switch"
                    onClick={() => void saveProvider(p.id, { enabled: !p.enabled })}
                  />
                </div>
              );
            })}

            <div
              className="px-5 py-3 text-[12px] flex items-center gap-2"
              style={{ color: 'var(--mu)' }}
            >
              <ShieldCheck size={14} style={{ color: 'var(--ac2)' }} />
              API 密钥保存在 Windows 凭据管理器中，不会以明文写入磁盘。
            </div>
          </div>
        )}
      </div>

      {/* API Key Modal */}
      {editingProvider && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center p-4"
          style={{ background: 'rgba(0,0,0,0.5)', backdropFilter: 'blur(3px)' }}
          onClick={(e) => {
            if (e.target === e.currentTarget) setEditingProvider(null);
          }}
        >
          <div className="sf-popover sf-pop-in w-[460px] max-w-full p-5">
            <div className="flex items-center justify-between mb-3">
              <div className="font-semibold text-[15px]">配置 {editingProvider.name}</div>
              <button type="button" className="sf-ib" onClick={() => setEditingProvider(null)}>
                <X size={16} />
              </button>
            </div>

            <div className="flex flex-col gap-3">
              <div>
                <label className="text-[12px] block mb-1" style={{ color: 'var(--mu)' }}>
                  API Key（写入系统凭据管理器）
                </label>
                <input
                  type="password"
                  autoFocus
                  value={apiKeyDraft}
                  onChange={(e) => setApiKeyDraft(e.target.value)}
                  placeholder={editingProvider.hasApiKey ? '已安全保存，留空则保持不变' : 'sk-...'}
                  className="sf-input w-full sf-mono"
                />
              </div>

              <div>
                <label className="text-[12px] block mb-1" style={{ color: 'var(--mu)' }}>
                  模型名称
                </label>
                <input
                  value={modelDraft}
                  onChange={(e) => setModelDraft(e.target.value)}
                  className="sf-input w-full sf-mono"
                />
              </div>

              <div>
                <label className="text-[12px] block mb-1" style={{ color: 'var(--mu)' }}>
                  Base URL（可选，支持中转或本地兼容端点）
                </label>
                <input
                  value={baseUrlDraft}
                  onChange={(e) => setBaseUrlDraft(e.target.value)}
                  placeholder="https://api.deepseek.com/v1"
                  className="sf-input w-full sf-mono"
                />
              </div>
            </div>

            <div className="flex justify-end gap-2 mt-5">
              <button
                type="button"
                className="sf-btn sf-btn-ghost"
                onClick={() => setEditingProvider(null)}
              >
                取消
              </button>
              <button
                type="button"
                className="sf-btn sf-btn-primary"
                onClick={() => void handleSaveProvider()}
              >
                保存配置
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
