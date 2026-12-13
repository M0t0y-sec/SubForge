import { useEffect, useMemo, useRef, useState } from 'react';
import {
  ArrowRight,
  Check,
  ChevronDown,
  FileText,
  Folder,
  FolderOpen,
  Globe,
  Link2,
  Mic,
  Sparkles,
  Trash2,
  Upload,
  X,
  Zap,
} from 'lucide-react';
import { useAppStore } from '../store/useAppStore';
import { bridge } from '../lib/bridge';
import { formatDuration, langLabel, shortLangPair } from '../lib/format';
import { AnchoredPopover } from '../components/AnchoredPopover';
import type { SubtitleFormat, TranslationMode } from '../types/subforge';

const SOURCE_LANGS = ['auto', 'en', 'ja', 'ko', 'fr', 'de', 'es', 'zh-CN'];
const TARGET_LANGS = ['zh-CN', 'zh-TW', 'en', 'ja', 'ko'];
const FALLBACK_ASR_OPTIONS = [
  { id: 'whisper-large-v3-turbo', engine: 'Whisper large-v3-turbo', label: '本地 · Whisper Turbo', desc: '均衡推荐 · 99 语言', minsPerHr: 4, ready: false },
  { id: 'sensevoice-small', engine: 'SenseVoice Small', label: '本地 · SenseVoice', desc: '中日韩极速 · 120× 实时', minsPerHr: 1.5, ready: false },
  { id: 'whisper-large-v3', engine: 'Whisper large-v3', label: '本地 · Whisper v3', desc: '最高精度 · 复杂噪音', minsPerHr: 7, ready: false },
];
const CLOUD_ASR_OPTIONS = [
  { id: 'groq-whisper', engine: 'Groq Whisper v3', label: '云端 · Groq Whisper', desc: '超低延迟 · 需联网', minsPerHr: 1.2, ready: true },
  { id: 'demo-asr', engine: 'demo', label: '演示 · 快速内置 ASR', desc: '零依赖体验流程', minsPerHr: 1, ready: true },
];
const CLOUD_TRANSLATOR_OPTIONS = [
  { id: 'deepseek', engine: 'DeepSeek V3', model: 'deepseek-chat', label: 'DeepSeek V3', costPerHr: 0.3, desc: '性价比极高 · 提示词缓存' },
  { id: 'openai', engine: 'OpenAI gpt-4.1-mini', model: 'gpt-4.1-mini', label: 'OpenAI gpt-4.1-mini', costPerHr: 0.65, desc: '自然流畅 · 多语精准' },
  { id: 'gemini', engine: 'Gemini 2.5 Flash', model: 'gemini-2.5-flash', label: 'Gemini 2.5 Flash', costPerHr: 0.22, desc: '低延迟 · 长上下文' },
];
const TRANSLATION_MODES: Array<{ id: TranslationMode; label: string; desc: string; mult: number }> = [
  { id: 'fast', label: '快速', desc: '传统 MT / 单步直译', mult: 0.6 },
  { id: 'standard', label: '标准', desc: 'LLM 上下文 + 术语表', mult: 1.0 },
  { id: 'polish', label: '精修', desc: '两遍反思润色 · 压缩语速', mult: 1.75 },
];
const OUTPUT_OPTIONS: Array<{ format: SubtitleFormat; bilingual: boolean; label: string }> = [
  { format: 'srt', bilingual: true, label: '双语 SRT' },
  { format: 'srt', bilingual: false, label: '单语 SRT' },
  { format: 'ass', bilingual: true, label: '双语 ASS（精美样式）' },
  { format: 'vtt', bilingual: true, label: '双语 WebVTT' },
  { format: 'mkv_soft', bilingual: true, label: '软字幕封装 MKV' },
  { format: 'mp4_hard', bilingual: true, label: '硬字幕烧录 MP4' },
];

type OpenChip = null | 'lang' | 'asr' | 'trans' | 'output';

function getGreeting(): string {
  const hr = new Date().getHours();
  if (hr < 6) return '夜深了';
  if (hr < 12) return '上午好';
  if (hr < 18) return '下午好';
  return '晚上好';
}

export function HomeView() {
  const preset = useAppStore((s) => s.preset);
  const updatePreset = useAppStore((s) => s.updatePreset);
  const models = useAppStore((s) => s.models);
  const projects = useAppStore((s) => s.projects);
  const createJobFromPaths = useAppStore((s) => s.createJobFromPaths);
  const openProjectInEditor = useAppStore((s) => s.openProjectInEditor);
  const selectJob = useAppStore((s) => s.selectJob);
  const deleteJob = useAppStore((s) => s.deleteJob);
  const setActiveView = useAppStore((s) => s.setActiveView);
  const dropFlashToken = useAppStore((s) => s.dropFlashToken);
  const showToast = useAppStore((s) => s.showToast);

  const [dragOver, setDragOver] = useState(false);
  const [flashOver, setFlashOver] = useState(false);
  const [openChip, setOpenChip] = useState<OpenChip>(null);
  const [urlModalOpen, setUrlModalOpen] = useState(false);
  const [urlInput, setUrlInput] = useState('');
  const hiddenFileRef = useRef<HTMLInputElement>(null);
  const langChipRef = useRef<HTMLButtonElement>(null);
  const asrChipRef = useRef<HTMLButtonElement>(null);
  const transChipRef = useRef<HTMLButtonElement>(null);
  const outputChipRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (dropFlashToken === 0) return;
    setFlashOver(true);
    const t = window.setTimeout(() => setFlashOver(false), 750);
    return () => window.clearTimeout(t);
  }, [dropFlashToken]);

  // Support Ctrl+V paste on Home view
  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable)) {
        return;
      }
      const text = e.clipboardData?.getData('text')?.trim();
      if (text && (/^https?:\/\//i.test(text) || /\.(mp4|mkv|mov|mp3|wav|m4a|webm)$/i.test(text))) {
        e.preventDefault();
        if (/^https?:\/\//i.test(text)) {
          void createJobFromPaths([], text);
        } else {
          void createJobFromPaths([text]);
        }
      }
    };
    window.addEventListener('paste', onPaste);
    return () => window.removeEventListener('paste', onPaste);
  }, [createJobFromPaths]);

  const asrOptions = useMemo(() => {
    const localAsr = models
      .filter((m) => m.category === 'asr')
      .map((m) => ({
        id: m.id,
        engine: m.name,
        label: `本地 · ${m.name}`,
        desc: m.localPath ? m.localPath : `${m.speedLabel} · ${m.languagesLabel}`,
        minsPerHr: m.id.includes('sensevoice') ? 1.5 : m.id.includes('turbo') ? 4 : 7,
        ready: m.status === 'active' || m.status === 'installed',
      }));
    const list = localAsr.length > 0 ? localAsr : FALLBACK_ASR_OPTIONS;
    // Put ready/installed local models first, then cloud/demo
    const sortedLocal = [...list].sort((a, b) => Number(b.ready) - Number(a.ready));
    return [...sortedLocal, ...CLOUD_ASR_OPTIONS];
  }, [models]);

  const ollamaTranslatorOptions = useMemo(() => {
    return models
      .filter((m) => m.category === 'translation' && (m.source === 'ollama' || m.engine === 'ollama'))
      .map((m) => {
        const modelName = m.id.startsWith('ollama:') ? m.id.slice('ollama:'.length) : m.name;
        return {
          id: m.id,
          engine: `ollama:${modelName}`,
          provider: 'ollama',
          model: modelName,
          label: `本地 Ollama · ${modelName}`,
          shortLabel: `Ollama · ${modelName}`,
          costPerHr: 0,
          desc: m.description,
          recommended: m.tags.some((t) => t.label === '推荐'),
        };
      });
  }, [models]);

  const estimate = useMemo(() => {
    const asr =
      asrOptions.find((a) => a.id === preset.asrModel || a.engine === preset.asrEngine) ??
      asrOptions[0];
    const isLocalTrans =
      preset.translatorProvider === 'ollama' ||
      preset.translatorEngine.startsWith('ollama:') ||
      preset.translatorEngine.includes('本地');
    const cloudTrans = CLOUD_TRANSLATOR_OPTIONS.find(
      (t) => t.id === preset.translatorProvider || t.engine === preset.translatorEngine,
    );
    const mode = TRANSLATION_MODES.find((m) => m.id === preset.translationMode) ?? TRANSLATION_MODES[1];
    const mins = Math.max(1, Math.round((asr?.minsPerHr ?? 4) * (mode.id === 'polish' ? 1.25 : 1)));
    const cost = isLocalTrans ? 0 : (cloudTrans?.costPerHr ?? 0.3) * mode.mult;
    return {
      mins,
      costLabel: cost === 0 ? '免费离线' : `约 ¥${cost.toFixed(2)}`,
    };
  }, [preset, asrOptions]);

  const handlePickFiles = async (directory: boolean) => {
    if (bridge.getRuntimeMode() === 'tauri') {
      const res = await bridge.pickMediaFiles(directory);
      if (res.paths.length > 0) {
        await createJobFromPaths(res.paths);
      }
      return;
    }
    if (!directory && hiddenFileRef.current) {
      hiddenFileRef.current.click();
      return;
    }
    const res = await bridge.pickMediaFiles(directory);
    if (res.paths.length > 0) {
      await createJobFromPaths(res.paths);
    }
  };

  const handleSubmitUrl = async () => {
    const clean = urlInput.trim();
    if (!clean) {
      showToast('请输入有效的视频或音频链接', 'wa');
      return;
    }
    setUrlModalOpen(false);
    setUrlInput('');
    await createJobFromPaths([], clean);
  };

  const currentAsrLabel =
    asrOptions.find((a) => a.id === preset.asrModel || a.engine === preset.asrEngine)?.label ??
    preset.asrEngine;
  const currentTransLabel = useMemo(() => {
    const ollamaMatch = ollamaTranslatorOptions.find(
      (o) => o.engine === preset.translatorEngine || o.model === preset.translatorModel,
    );
    if (ollamaMatch) return ollamaMatch.shortLabel;
    const cloudMatch = CLOUD_TRANSLATOR_OPTIONS.find(
      (c) => c.engine === preset.translatorEngine || c.id === preset.translatorProvider,
    );
    return cloudMatch?.label ?? preset.translatorEngine;
  }, [ollamaTranslatorOptions, preset.translatorEngine, preset.translatorModel, preset.translatorProvider]);
  const currentModeLabel = TRANSLATION_MODES.find((m) => m.id === preset.translationMode)?.label ?? '标准';
  const currentOutputLabel =
    OUTPUT_OPTIONS.find((o) => o.format === preset.outputFormat && o.bilingual === preset.bilingual)?.label ??
    `${preset.bilingual ? '双语 ' : ''}${preset.outputFormat.toUpperCase()}`;

  return (
    <div className="h-full overflow-y-auto">
      <div className="max-w-[1040px] mx-auto px-10 pt-10 pb-14">
        {/* Greeting */}
        <div className="mb-7 sf-fade-in">
          <h1 className="text-[28px] font-semibold tracking-[-0.015em] leading-tight">
            {getGreeting()}，Lin
          </h1>
          <p className="mt-1.5 text-[14px]" style={{ color: 'var(--mu)' }}>
            拖入一个视频，几分钟后得到精准的双语字幕。
          </p>
        </div>

        {/* Hidden browser file input */}
        <input
          ref={hiddenFileRef}
          type="file"
          multiple
          accept="video/*,audio/*,.mkv,.mov,.mp4,.mp3,.wav,.m4a,.flac"
          className="hidden"
          onChange={(e) => {
            const files = Array.from(e.target.files ?? []);
            if (files.length > 0) {
              void createJobFromPaths(files.map((f) => f.name));
            }
            e.target.value = '';
          }}
        />

        {/* Hero Drag-and-Drop Zone */}
        <div
          className={`sf-card sf-drop p-2 sf-fade-in ${dragOver || flashOver ? 'over' : ''}`}
          style={{ animationDelay: '50ms' }}
          onDragEnter={(e) => {
            e.preventDefault();
            setDragOver(true);
          }}
          onDragOver={(e) => {
            e.preventDefault();
            setDragOver(true);
          }}
          onDragLeave={(e) => {
            e.preventDefault();
            if (!e.currentTarget.contains(e.relatedTarget as Node | null)) {
              setDragOver(false);
            }
          }}
          onDrop={(e) => {
            e.preventDefault();
            setDragOver(false);
            const files = Array.from(e.dataTransfer.files ?? []);
            if (files.length > 0) {
              void createJobFromPaths(files.map((f) => f.name));
            } else {
              void createJobFromPaths(['Dropped_Video_Sample.mkv']);
            }
          }}
        >
          <div className="absolute inset-0 rounded-[14px] overflow-hidden pointer-events-none">
            <div className="sf-glow" />
          </div>

          <div className="sf-dz relative flex flex-col items-center justify-center text-center py-12 px-6">
            <div
              className="w-14 h-14 rounded-2xl grid place-items-center mb-4"
              style={{ background: 'var(--acs)', color: 'var(--ac2)' }}
            >
              <Upload size={24} />
            </div>
            <div className="text-[17px] font-semibold tracking-[-0.01em]">拖入视频或音频文件</div>
            <div className="mt-1.5" style={{ color: 'var(--mu)' }}>
              MP4 · MKV · MOV · MP3 · WAV，支持文件夹批量导入和在线链接
            </div>
            <div className="flex flex-wrap items-center justify-center gap-2 mt-5">
              <button
                type="button"
                className="sf-btn sf-btn-primary"
                onClick={() => void handlePickFiles(false)}
              >
                <Folder size={15} />
                选择文件
              </button>
              <button
                type="button"
                className="sf-btn sf-btn-ghost"
                onClick={() => void handlePickFiles(true)}
              >
                <FolderOpen size={15} />
                批量文件夹
              </button>
              <button
                type="button"
                className="sf-btn sf-btn-ghost"
                onClick={() => setUrlModalOpen(true)}
              >
                <Link2 size={15} />
                粘贴链接
              </button>
            </div>
            <div
              className="text-[11.5px] mt-3 flex items-center gap-1.5"
              style={{ color: 'var(--fa)' }}
            >
              也可以直接按 <span className="sf-kbd">Ctrl</span>
              <span className="sf-kbd">V</span> 粘贴链接或路径
            </div>
          </div>

          {/* Preset Chips Bar */}
          <div className="relative flex flex-wrap items-center gap-2 px-3 pt-3 pb-1.5">
            {/* Language Pair Chip */}
            <button
              ref={langChipRef}
              type="button"
              className={`sf-chip ${openChip === 'lang' ? 'open' : ''}`}
              onClick={() => setOpenChip(openChip === 'lang' ? null : 'lang')}
            >
              <Globe size={14} style={{ color: 'var(--mu)' }} />
              <span style={{ color: 'var(--mu)' }}>{langLabel(preset.sourceLang)}</span>
              <ArrowRight size={12} style={{ color: 'var(--fa)' }} />
              <span>{langLabel(preset.targetLang)}</span>
              <ChevronDown size={12} style={{ color: 'var(--fa)' }} />
            </button>
            <AnchoredPopover
              open={openChip === 'lang'}
              anchorRef={langChipRef}
              onClose={() => setOpenChip(null)}
              width={300}
              className="p-3"
            >
              <div className="text-[11px] mb-1.5" style={{ color: 'var(--mu)' }}>源语言</div>
              <div className="flex flex-wrap gap-1.5 mb-3">
                {SOURCE_LANGS.map((code) => (
                  <button
                    key={code}
                    type="button"
                    onClick={() => updatePreset({ sourceLang: code })}
                    className="px-2.5 h-7 rounded-md text-[12px] cursor-pointer transition-colors"
                    style={{
                      background: preset.sourceLang === code ? 'var(--acs)' : 'var(--s2)',
                      color: preset.sourceLang === code ? 'var(--ac2)' : 'var(--tx)',
                    }}
                  >
                    {langLabel(code)}
                  </button>
                ))}
              </div>
              <div className="text-[11px] mb-1.5" style={{ color: 'var(--mu)' }}>目标语言</div>
              <div className="flex flex-wrap gap-1.5">
                {TARGET_LANGS.map((code) => (
                  <button
                    key={code}
                    type="button"
                    onClick={() => {
                      updatePreset({ targetLang: code });
                      setOpenChip(null);
                    }}
                    className="px-2.5 h-7 rounded-md text-[12px] cursor-pointer transition-colors"
                    style={{
                      background: preset.targetLang === code ? 'var(--acs)' : 'var(--s2)',
                      color: preset.targetLang === code ? 'var(--ac2)' : 'var(--tx)',
                    }}
                  >
                    {langLabel(code)}
                  </button>
                ))}
              </div>
            </AnchoredPopover>

            {/* ASR Engine Chip */}
            <button
              ref={asrChipRef}
              type="button"
              className={`sf-chip ${openChip === 'asr' ? 'open' : ''}`}
              onClick={() => setOpenChip(openChip === 'asr' ? null : 'asr')}
            >
              <Mic size={14} style={{ color: 'var(--mu)' }} />
              <span style={{ color: 'var(--mu)' }}>识别</span>
              <span>{currentAsrLabel}</span>
              <ChevronDown size={12} style={{ color: 'var(--fa)' }} />
            </button>
            <AnchoredPopover
              open={openChip === 'asr'}
              anchorRef={asrChipRef}
              onClose={() => setOpenChip(null)}
              width={310}
              className="p-1.5"
            >
              {asrOptions.map((opt) => {
                const selected = preset.asrModel === opt.id || preset.asrEngine === opt.engine;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    onClick={() => {
                      updatePreset({ asrEngine: opt.engine, asrModel: opt.id });
                      setOpenChip(null);
                    }}
                    className="w-full flex items-center gap-2 px-2.5 py-2 rounded-lg text-left hover:bg-[var(--s2)] cursor-pointer"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5">
                        <span className="text-[12.5px] font-medium truncate">{opt.label}</span>
                        {opt.ready && opt.label.startsWith('本地') && (
                          <span className="sf-tag sf-tag-ok">已就绪</span>
                        )}
                      </div>
                      <div className="text-[11px] truncate" style={{ color: 'var(--mu)' }} title={opt.desc}>
                        {opt.desc}
                      </div>
                    </div>
                    {selected && <Check size={14} style={{ color: 'var(--ac2)' }} className="flex-none" />}
                  </button>
                );
              })}
            </AnchoredPopover>

            {/* Translation Engine & Mode Chip */}
            <button
              ref={transChipRef}
              type="button"
              className={`sf-chip ${openChip === 'trans' ? 'open' : ''}`}
              onClick={() => setOpenChip(openChip === 'trans' ? null : 'trans')}
            >
              <Sparkles size={14} style={{ color: 'var(--mu)' }} />
              <span style={{ color: 'var(--mu)' }}>翻译</span>
              <span>
                {currentTransLabel} · {currentModeLabel}
              </span>
              <ChevronDown size={12} style={{ color: 'var(--fa)' }} />
            </button>
            <AnchoredPopover
              open={openChip === 'trans'}
              anchorRef={transChipRef}
              onClose={() => setOpenChip(null)}
              width={320}
              className="p-2"
            >
              {ollamaTranslatorOptions.length > 0 && (
                <>
                  <div className="text-[11px] px-2 py-1 flex items-center justify-between" style={{ color: 'var(--mu)' }}>
                    <span>本地 Ollama 模型</span>
                    <span className="sf-tag sf-tag-ok">免费离线</span>
                  </div>
                  {ollamaTranslatorOptions.map((opt) => {
                    const selected =
                      preset.translatorEngine === opt.engine ||
                      (preset.translatorProvider === 'ollama' && preset.translatorModel === opt.model);
                    return (
                      <button
                        key={opt.id}
                        type="button"
                        onClick={() =>
                          updatePreset({
                            translatorEngine: opt.engine,
                            translatorProvider: opt.provider,
                            translatorModel: opt.model,
                          })
                        }
                        className="w-full flex items-center gap-2 px-2.5 py-1.5 rounded-lg text-left hover:bg-[var(--s2)] cursor-pointer"
                      >
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5">
                            <span className="text-[12.5px] font-medium truncate">{opt.label}</span>
                            {opt.recommended && <span className="sf-tag sf-tag-ac">推荐</span>}
                          </div>
                          <div className="text-[11px] truncate" style={{ color: 'var(--mu)' }}>
                            {opt.desc}
                          </div>
                        </div>
                        {selected && <Check size={14} style={{ color: 'var(--ac2)' }} className="flex-none" />}
                      </button>
                    );
                  })}
                  <div className="border-t my-2" style={{ borderColor: 'var(--bd)' }} />
                </>
              )}

              <div className="text-[11px] px-2 py-1" style={{ color: 'var(--mu)' }}>云端翻译服务</div>
              {CLOUD_TRANSLATOR_OPTIONS.map((opt) => {
                const selected =
                  preset.translatorProvider === opt.id || preset.translatorEngine === opt.engine;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    onClick={() =>
                      updatePreset({
                        translatorEngine: opt.engine,
                        translatorProvider: opt.id,
                        translatorModel: opt.model,
                      })
                    }
                    className="w-full flex items-center gap-2 px-2.5 py-1.5 rounded-lg text-left hover:bg-[var(--s2)] cursor-pointer"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="text-[12.5px] font-medium">{opt.label}</div>
                      <div className="text-[11px]" style={{ color: 'var(--mu)' }}>{opt.desc}</div>
                    </div>
                    {selected && <Check size={14} style={{ color: 'var(--ac2)' }} className="flex-none" />}
                  </button>
                );
              })}
              <div className="border-t my-2" style={{ borderColor: 'var(--bd)' }} />
              <div className="text-[11px] px-2 pb-1.5" style={{ color: 'var(--mu)' }}>翻译模式</div>
              <div className="grid grid-cols-3 gap-1.5 px-1 pb-1">
                {TRANSLATION_MODES.map((m) => (
                  <button
                    key={m.id}
                    type="button"
                    onClick={() => {
                      updatePreset({ translationMode: m.id });
                      setOpenChip(null);
                    }}
                    className="p-2 rounded-lg text-left border cursor-pointer transition-colors"
                    style={{
                      background: preset.translationMode === m.id ? 'var(--acs)' : 'var(--s2)',
                      borderColor: preset.translationMode === m.id ? 'var(--ac)' : 'var(--bd)',
                    }}
                  >
                    <div className="text-[12px] font-medium">{m.label}</div>
                    <div className="text-[10.5px] leading-tight mt-0.5" style={{ color: 'var(--mu)' }}>
                      {m.desc}
                    </div>
                  </button>
                ))}
              </div>
            </AnchoredPopover>

            {/* Output Format Chip */}
            <button
              ref={outputChipRef}
              type="button"
              className={`sf-chip ${openChip === 'output' ? 'open' : ''}`}
              onClick={() => setOpenChip(openChip === 'output' ? null : 'output')}
            >
              <FileText size={14} style={{ color: 'var(--mu)' }} />
              <span style={{ color: 'var(--mu)' }}>输出</span>
              <span>{currentOutputLabel}</span>
              <ChevronDown size={12} style={{ color: 'var(--fa)' }} />
            </button>
            <AnchoredPopover
              open={openChip === 'output'}
              anchorRef={outputChipRef}
              onClose={() => setOpenChip(null)}
              width={230}
              className="p-1.5"
            >
              {OUTPUT_OPTIONS.map((opt) => {
                const selected =
                  preset.outputFormat === opt.format && preset.bilingual === opt.bilingual;
                return (
                  <button
                    key={opt.label}
                    type="button"
                    onClick={() => {
                      updatePreset({ outputFormat: opt.format, bilingual: opt.bilingual });
                      setOpenChip(null);
                    }}
                    className="w-full flex items-center justify-between px-2.5 py-2 rounded-lg text-left text-[12.5px] hover:bg-[var(--s2)] cursor-pointer"
                  >
                    <span>{opt.label}</span>
                    {selected && <Check size={14} style={{ color: 'var(--ac2)' }} />}
                  </button>
                );
              })}
            </AnchoredPopover>

            {/* Live ETA & Cost Preview */}
            <div
              className="ml-auto text-[12px] flex items-center gap-1.5 sf-mono"
              style={{ color: 'var(--mu)' }}
            >
              <Zap size={13} style={{ color: 'var(--ac2)' }} />
              <span>
                1 小时视频约 {estimate.mins} 分钟 · {estimate.costLabel}
              </span>
            </div>
          </div>
        </div>

        {/* 3 KPI Cards */}
        <div className="grid grid-cols-3 gap-3 mt-4 sf-fade-in" style={{ animationDelay: '100ms' }}>
          <div className="sf-card p-4">
            <div className="text-[12px]" style={{ color: 'var(--mu)' }}>本月处理时长</div>
            <div className="flex items-baseline gap-1.5 mt-1.5">
              <span className="text-[24px] font-semibold tracking-tight sf-mono">42.6</span>
              <span style={{ color: 'var(--mu)' }}>小时</span>
              <span className="sf-tag sf-tag-ok ml-auto sf-mono">+18%</span>
            </div>
          </div>

          <div className="sf-card p-4">
            <div className="text-[12px]" style={{ color: 'var(--mu)' }}>平均速度</div>
            <div className="flex items-baseline gap-1.5 mt-1.5">
              <span className="text-[24px] font-semibold tracking-tight sf-mono">23×</span>
              <span style={{ color: 'var(--mu)' }}>实时</span>
              <span className="sf-tag sf-tag-mu ml-auto">GPU 加速</span>
            </div>
          </div>

          <div className="sf-card p-4">
            <div className="text-[12px]" style={{ color: 'var(--mu)' }}>本月 API 花费</div>
            <div className="flex items-baseline gap-1.5 mt-1.5">
              <span className="text-[24px] font-semibold tracking-tight sf-mono">¥18.40</span>
              <span className="sf-tag sf-tag-ac ml-auto sf-mono">缓存节省 ¥9.12</span>
            </div>
          </div>
        </div>

        {/* Recent Projects */}
        <div className="flex items-center mt-9 mb-3">
          <h2 className="text-[15px] font-semibold tracking-[-0.01em]">最近项目</h2>
          <button
            type="button"
            className="sf-btn sf-btn-quiet ml-auto h-7 text-[12px]"
            onClick={() => setActiveView('tasks')}
          >
            查看全部
            <ArrowRight size={13} />
          </button>
        </div>

        <div className="grid grid-cols-4 gap-4">
          {projects.slice(0, 4).map((proj, i) => {
            const isRunning = proj.status === 'running';
            const openProject = () => {
              if (proj.status === 'completed' || (i === 0 && proj.status !== 'failed')) {
                void openProjectInEditor(proj.id);
              } else {
                void selectJob(proj.id);
                setActiveView('tasks');
              }
            };
            return (
              <div
                key={proj.id}
                role="button"
                tabIndex={0}
                onClick={openProject}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    openProject();
                  }
                }}
                className="text-left group cursor-pointer sf-fade-in transition-transform duration-200 hover:-translate-y-0.5"
                style={{ animationDelay: `${150 + i * 50}ms` }}
              >
                <div
                  className="sf-thumb transition-shadow group-hover:shadow-[0_0_0_1px_var(--bd2)]"
                  style={{ background: proj.thumbnailGradient }}
                >
                  <button
                    type="button"
                    className="absolute right-2 top-2 z-20 w-6 h-6 rounded-md grid place-items-center text-white/85 hover:text-white opacity-0 group-hover:opacity-100 focus:opacity-100 transition-opacity cursor-pointer"
                    style={{ background: 'rgba(0, 0, 0, 0.58)', backdropFilter: 'blur(4px)' }}
                    title="删除项目"
                    aria-label={`删除项目 ${proj.name}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      void deleteJob(proj.id);
                    }}
                  >
                    <Trash2 size={12} />
                  </button>
                  <span
                    className="absolute right-2 bottom-2 sf-tag text-white z-10 sf-mono"
                    style={{ background: 'rgba(0, 0, 0, 0.58)' }}
                  >
                    {formatDuration(proj.durationSec)}
                  </span>
                  {isRunning && (
                    <div
                      className="absolute left-0 bottom-0 h-[3px] z-10 transition-all duration-500"
                      style={{ width: `${proj.progress}%`, background: 'var(--ac)' }}
                    />
                  )}
                </div>
                <div className="mt-2.5 font-medium truncate">
                  {proj.name.replace(/\.[^.]+$/, '')}
                </div>
                <div className="flex items-center gap-1.5 text-[12px] mt-0.5" style={{ color: 'var(--mu)' }}>
                  <span className="truncate">{shortLangPair(proj.sourceLang, proj.targetLang, proj.bilingual)}</span>
                  <span style={{ color: 'var(--fa)' }}>·</span>
                  <span
                    style={{
                      color:
                        proj.status === 'failed'
                          ? 'var(--er)'
                          : isRunning
                            ? 'var(--ac2)'
                            : 'var(--mu)',
                    }}
                    className="flex-none"
                  >
                    {proj.updatedAtLabel}
                  </span>
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* Paste URL Modal */}
      {urlModalOpen && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center p-4"
          style={{ background: 'rgba(0,0,0,0.5)', backdropFilter: 'blur(3px)' }}
          onClick={(e) => {
            if (e.target === e.currentTarget) setUrlModalOpen(false);
          }}
        >
          <div className="sf-popover sf-pop-in w-[460px] max-w-full p-5">
            <div className="flex items-center justify-between mb-3">
              <div className="font-semibold text-[15px]">粘贴在线视频 / 音频链接</div>
              <button type="button" className="sf-ib" onClick={() => setUrlModalOpen(false)}>
                <X size={16} />
              </button>
            </div>
            <p className="text-[12.5px] mb-3" style={{ color: 'var(--mu)' }}>
              支持 YouTube、Bilibili、Podcast RSS 或直链音频，将自动流式提取音轨并生成字幕。
            </p>
            <input
              autoFocus
              value={urlInput}
              onChange={(e) => setUrlInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') void handleSubmitUrl();
              }}
              placeholder="https://www.youtube.com/watch?v=..."
              className="sf-input w-full"
            />
            <div className="flex justify-end gap-2 mt-4">
              <button type="button" className="sf-btn sf-btn-ghost" onClick={() => setUrlModalOpen(false)}>
                取消
              </button>
              <button type="button" className="sf-btn sf-btn-primary" onClick={() => void handleSubmitUrl()}>
                开始处理
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
