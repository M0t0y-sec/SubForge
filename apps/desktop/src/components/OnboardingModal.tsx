import { useState } from 'react';
import { Check, Cloud, Cpu, Download, HardDrive, Play, ShieldCheck, Sparkles, X, Zap } from 'lucide-react';
import { useAppStore } from '../store/useAppStore';

export function OnboardingModal() {
  const open = useAppStore((s) => s.onboardingOpen);
  const setOpen = useAppStore((s) => s.setOnboardingOpen);
  const hardware = useAppStore((s) => s.hardware);
  const updateSettings = useAppStore((s) => s.updateSettings);
  const downloadModel = useAppStore((s) => s.downloadModel);
  const openProjectInEditor = useAppStore((s) => s.openProjectInEditor);
  const showToast = useAppStore((s) => s.showToast);

  const [step, setStep] = useState<1 | 2 | 3>(1);
  const [selectedMode, setSelectedMode] = useState<'local_first' | 'cloud_boost'>('local_first');
  const [downloadStarted, setDownloadStarted] = useState(false);

  if (!open) return null;

  const finish = async (openSample = false) => {
    await updateSettings({
      onboardingCompleted: true,
      userMode: selectedMode,
      localFirstMode: selectedMode === 'local_first',
    });
    setOpen(false);
    setStep(1);
    if (openSample) {
      await openProjectInEditor('proj-lightning');
      showToast('已加载内置示例视频「Lightning_Documentary_4K」，按 Space 即可预览', 'ok');
    } else {
      showToast('配置已就绪，拖入视频即可开始生成字幕', 'ok');
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center p-4"
      style={{ background: 'rgba(0,0,0,0.55)', backdropFilter: 'blur(4px)' }}
      role="dialog"
      aria-modal="true"
      aria-label="首次启动向导"
    >
      <div className="sf-popover sf-pop-in w-[560px] max-w-full overflow-hidden">
        {/* Header */}
        <div
          className="flex items-center justify-between px-6 py-4 border-b"
          style={{ borderColor: 'var(--bd)' }}
        >
          <div className="flex items-center gap-2.5">
            <div
              className="w-7 h-7 rounded-lg grid place-items-center"
              style={{ background: 'var(--acs)', color: 'var(--ac2)' }}
            >
              <Sparkles size={15} />
            </div>
            <div>
              <div className="font-semibold text-[14.5px]">欢迎使用 SubForge</div>
              <div className="text-[11.5px]" style={{ color: 'var(--mu)' }}>
                30 秒完成硬件适配与模型准备 · 第 {step} / 3 步
              </div>
            </div>
          </div>
          <button
            type="button"
            className="sf-ib"
            aria-label="关闭向导"
            onClick={() => void finish(false)}
          >
            <X size={16} />
          </button>
        </div>

        {/* Step Indicator */}
        <div className="flex gap-1.5 px-6 pt-4">
          {[1, 2, 3].map((s) => (
            <div
              key={s}
              className="h-1 flex-1 rounded-full transition-colors"
              style={{ background: s <= step ? 'var(--ac)' : 'var(--s3)' }}
            />
          ))}
        </div>

        {/* Body */}
        <div className="p-6">
          {step === 1 && (
            <div className="sf-fade-in">
              <div className="text-[18px] font-semibold tracking-tight">已自动检测你的硬件性能</div>
              <p className="mt-1 text-[13px]" style={{ color: 'var(--mu)' }}>
                根据显卡与内存自动匹配最优推理方案，无需手动调参。
              </p>

              <div
                className="rounded-xl p-4 mt-4 border"
                style={{ background: 'var(--s2)', borderColor: 'var(--bd)' }}
              >
                <div className="flex items-center gap-3">
                  <div
                    className="w-10 h-10 rounded-xl grid place-items-center flex-none"
                    style={{ background: 'var(--acs)', color: 'var(--ac2)' }}
                  >
                    <Cpu size={20} />
                  </div>
                  <div className="min-w-0">
                    <div className="font-semibold text-[14px]">{hardware.gpuName}</div>
                    <div className="text-[12px] sf-mono mt-0.5" style={{ color: 'var(--mu)' }}>
                      {hardware.vramTotalGb} GB VRAM · {hardware.ramTotalGb} GB RAM ·{' '}
                      {hardware.cudaVersion ? `CUDA ${hardware.cudaVersion}` : hardware.backend.toUpperCase()}
                    </div>
                  </div>
                  <span className="sf-tag sf-tag-ok ml-auto">
                    <Check size={12} /> 硬件加速可用
                  </span>
                </div>

                <div
                  className="mt-4 pt-3 border-t flex items-center gap-2 text-[13px]"
                  style={{ borderColor: 'var(--bd)' }}
                >
                  <Zap size={15} style={{ color: 'var(--ac2)' }} />
                  <span>
                    你的电脑处理 1 小时视频约需{' '}
                    <strong className="sf-mono">{hardware.estimatedMinutesPerHourVideo} 分钟</strong>（约{' '}
                    <span className="sf-mono">{hardware.estimatedSpeedMultiplier}×</span> 实时）
                  </span>
                </div>
              </div>
            </div>
          )}

          {step === 2 && (
            <div className="sf-fade-in">
              <div className="text-[18px] font-semibold tracking-tight">选择你的首选处理方式</div>
              <p className="mt-1 text-[13px]" style={{ color: 'var(--mu)' }}>
                之后随时可以在左下角或“模型与服务”中自由切换。
              </p>

              <div className="grid grid-cols-2 gap-3 mt-4">
                <button
                  type="button"
                  onClick={() => setSelectedMode('local_first')}
                  className="rounded-xl p-4 text-left border transition-all cursor-pointer"
                  style={{
                    background: selectedMode === 'local_first' ? 'var(--acs)' : 'var(--s2)',
                    borderColor: selectedMode === 'local_first' ? 'var(--ac)' : 'var(--bd)',
                  }}
                >
                  <div className="flex items-center justify-between mb-2">
                    <HardDrive size={18} style={{ color: 'var(--ac2)' }} />
                    <span className="sf-tag sf-tag-ok">推荐</span>
                  </div>
                  <div className="font-semibold text-[14px]">完全本地优先</div>
                  <p className="text-[12px] mt-1 leading-relaxed" style={{ color: 'var(--mu)' }}>
                    免费、离线、隐私零上传。Whisper 本地识别 + 可选云端或本地 Qwen3 翻译。
                  </p>
                </button>

                <button
                  type="button"
                  onClick={() => setSelectedMode('cloud_boost')}
                  className="rounded-xl p-4 text-left border transition-all cursor-pointer"
                  style={{
                    background: selectedMode === 'cloud_boost' ? 'var(--acs)' : 'var(--s2)',
                    borderColor: selectedMode === 'cloud_boost' ? 'var(--ac)' : 'var(--bd)',
                  }}
                >
                  <div className="flex items-center justify-between mb-2">
                    <Cloud size={18} style={{ color: 'var(--ac2)' }} />
                    <span className="sf-tag sf-tag-mu">极速</span>
                  </div>
                  <div className="font-semibold text-[14px]">云端加速</div>
                  <p className="text-[12px] mt-1 leading-relaxed" style={{ color: 'var(--mu)' }}>
                    结合 DeepSeek V3 / Gemini 上下文翻译与多服务故障转移，1 小时约 ¥0.30。
                  </p>
                </button>
              </div>
            </div>
          )}

          {step === 3 && (
            <div className="sf-fade-in">
              <div className="text-[18px] font-semibold tracking-tight">准备推荐模型，或直接体验示例视频</div>
              <p className="mt-1 text-[13px]" style={{ color: 'var(--mu)' }}>
                模型下载在后台进行，支持断点续传与国内镜像，期间你可以先用内置示例视频体验编辑器。
              </p>

              <div
                className="rounded-xl p-4 mt-4 border flex items-center gap-3.5"
                style={{ background: 'var(--s2)', borderColor: 'var(--bd)' }}
              >
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2">
                    <span className="font-semibold">Whisper large-v3-turbo (INT8)</span>
                    <span className="sf-tag sf-tag-ac">1.6 GB</span>
                  </div>
                  <div className="text-[12px] mt-1" style={{ color: 'var(--mu)' }}>
                    镜像源：hf-mirror · 99 种语言 · Silero VAD v5 已内置
                  </div>
                </div>
                <button
                  type="button"
                  className="sf-btn sf-btn-ghost h-8 text-[12.5px]"
                  disabled={downloadStarted}
                  onClick={() => {
                    setDownloadStarted(true);
                    void downloadModel('qwen3-8b-q4', 'modelscope');
                  }}
                >
                  {downloadStarted ? (
                    <>
                      <Check size={14} style={{ color: 'var(--ok)' }} /> 后台下载中
                    </>
                  ) : (
                    <>
                      <Download size={14} /> 后台下载备用包
                    </>
                  )}
                </button>
              </div>

              <div className="flex items-center gap-2 text-[12px] mt-3" style={{ color: 'var(--mu)' }}>
                <ShieldCheck size={14} style={{ color: 'var(--ac2)' }} />
                <span>没有手头视频？点击下方「体验示例视频」10 秒看到双语字幕效果。</span>
              </div>
            </div>
          )}
        </div>

        {/* Footer */}
        <div
          className="flex items-center justify-between px-6 py-4 border-t"
          style={{ borderColor: 'var(--bd)', background: 'var(--s2)' }}
        >
          {step > 1 ? (
            <button
              type="button"
              className="sf-btn sf-btn-quiet"
              onClick={() => setStep((s) => (s === 3 ? 2 : 1))}
            >
              上一步
            </button>
          ) : (
            <button
              type="button"
              className="sf-btn sf-btn-quiet"
              onClick={() => void finish(false)}
            >
              跳过向导
            </button>
          )}

          <div className="flex items-center gap-2">
            {step < 3 ? (
              <button
                type="button"
                className="sf-btn sf-btn-primary"
                onClick={() => setStep((s) => (s === 1 ? 2 : 3))}
              >
                继续
              </button>
            ) : (
              <>
                <button
                  type="button"
                  className="sf-btn sf-btn-ghost"
                  onClick={() => void finish(true)}
                >
                  <Play size={14} />
                  体验示例视频
                </button>
                <button
                  type="button"
                  className="sf-btn sf-btn-primary"
                  onClick={() => void finish(false)}
                >
                  开始使用
                </button>
              </>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
