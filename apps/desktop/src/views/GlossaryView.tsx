import { useMemo, useRef, useState } from 'react';
import { Check, Download, Plus, Search, Sparkles, Trash2, Upload, X } from 'lucide-react';
import { useAppStore } from '../store/useAppStore';

export function GlossaryView() {
  const terms = useAppStore((s) => s.glossaryTerms);
  const suggestions = useAppStore((s) => s.glossarySuggestions);
  const upsertGlossaryTerm = useAppStore((s) => s.upsertGlossaryTerm);
  const deleteGlossaryTerm = useAppStore((s) => s.deleteGlossaryTerm);
  const acceptGlossarySuggestion = useAppStore((s) => s.acceptGlossarySuggestion);
  const dismissGlossarySuggestion = useAppStore((s) => s.dismissGlossarySuggestion);
  const importGlossaryCsv = useAppStore((s) => s.importGlossaryCsv);
  const showToast = useAppStore((s) => s.showToast);

  const [query, setQuery] = useState('');
  const [reviewExpanded, setReviewExpanded] = useState(false);
  const [addModalOpen, setAddModalOpen] = useState(false);
  const [sourceDraft, setSourceDraft] = useState('');
  const [targetDraft, setTargetDraft] = useState('');
  const [scopeDraft, setScopeDraft] = useState('global');
  const [doNotTranslate, setDoNotTranslate] = useState(false);

  const csvFileRef = useRef<HTMLInputElement>(null);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return terms;
    return terms.filter(
      (t) =>
        t.source.toLowerCase().includes(q) ||
        t.target.toLowerCase().includes(q) ||
        t.scopeLabel.toLowerCase().includes(q),
    );
  }, [terms, query]);

  const handleAddTerm = async () => {
    if (!sourceDraft.trim()) {
      showToast('请填写原文术语', 'wa');
      return;
    }
    const finalTarget = doNotTranslate
      ? `${sourceDraft.trim()}（不翻译）`
      : targetDraft.trim() || sourceDraft.trim();
    await upsertGlossaryTerm(sourceDraft.trim(), finalTarget, scopeDraft, 'manual', doNotTranslate);
    setSourceDraft('');
    setTargetDraft('');
    setDoNotTranslate(false);
    setAddModalOpen(false);
  };

  const handleExportCsv = () => {
    const header = 'source,target,scope,origin\n';
    const body = terms
      .map((t) => `"${t.source.replace(/"/g, '""')}","${t.target.replace(/"/g, '""')}","${t.scopeLabel}","${t.origin}"`)
      .join('\n');
    const blob = new Blob([header + body], { type: 'text/csv;charset=utf-8;' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = 'subforge-glossary.csv';
    a.click();
    URL.revokeObjectURL(url);
    showToast(`已导出 ${terms.length} 条术语至 subforge-glossary.csv`, 'ok');
  };

  return (
    <div className="h-full overflow-y-auto">
      <div className="max-w-[1040px] mx-auto px-10 pt-8 pb-14">
        {/* Header */}
        <div className="flex items-end gap-4 mb-5">
          <div>
            <h1 className="text-[22px] font-semibold tracking-[-0.01em]">术语库</h1>
            <p className="mt-1" style={{ color: 'var(--mu)' }}>
              翻译时强制使用这些译法，同一部作品的人名和专有名词前后一致。
            </p>
          </div>

          <div className="ml-auto flex items-center gap-2">
            <input
              ref={csvFileRef}
              type="file"
              accept=".csv,text/csv"
              className="hidden"
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (!file) return;
                const reader = new FileReader();
                reader.onload = () => {
                  void importGlossaryCsv(String(reader.result ?? ''));
                };
                reader.readAsText(file);
                e.target.value = '';
              }}
            />
            <button
              type="button"
              className="sf-btn sf-btn-ghost"
              onClick={() => csvFileRef.current?.click()}
            >
              <Upload size={14} />
              导入 CSV
            </button>
            <button type="button" className="sf-btn sf-btn-ghost" onClick={handleExportCsv}>
              <Download size={14} />
              导出 CSV
            </button>
            <button
              type="button"
              className="sf-btn sf-btn-primary"
              onClick={() => setAddModalOpen(true)}
            >
              <Plus size={14} />
              添加术语
            </button>
          </div>
        </div>

        {/* Search Bar */}
        <div className="relative mb-3 max-w-[340px]">
          <Search
            size={15}
            className="absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none"
            style={{ color: 'var(--mu)' }}
          />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索原文、译文或作用范围…"
            className="sf-input w-full pl-9"
          />
        </div>

        {/* Glossary Table */}
        <div className="sf-card overflow-hidden">
          <div
            className="grid grid-cols-[1.2fr_1.2fr_1fr_120px_60px] px-5 h-10 items-center text-[12px] border-b"
            style={{ borderColor: 'var(--bd)', color: 'var(--mu)' }}
          >
            <span>原文</span>
            <span>译文</span>
            <span>作用范围</span>
            <span>来源</span>
            <span />
          </div>

          {filtered.length === 0 ? (
            <div className="py-12 text-center">
              <div className="font-medium">没有匹配的术语</div>
              <p className="text-[12.5px] mt-1 mb-4" style={{ color: 'var(--mu)' }}>
                添加人名、地名或专业词汇，SubForge 会在所有翻译批次中强制统一。
              </p>
              <button
                type="button"
                className="sf-btn sf-btn-primary"
                onClick={() => setAddModalOpen(true)}
              >
                <Plus size={14} />
                添加第一条术语
              </button>
            </div>
          ) : (
            filtered.map((term) => (
              <div
                key={term.id}
                className="grid grid-cols-[1.2fr_1.2fr_1fr_120px_60px] px-5 h-12 items-center border-b last:border-b-0 transition-colors hover:bg-[var(--s2)]"
                style={{ borderColor: 'var(--bd)' }}
              >
                <span className="font-medium truncate pr-3">{term.source}</span>
                <span className="truncate pr-3">{term.target}</span>
                <span style={{ color: 'var(--mu)' }}>{term.scopeLabel}</span>
                <span>
                  <span className={`sf-tag ${term.origin === 'ai' ? 'sf-tag-ac' : 'sf-tag-mu'}`}>
                    {term.origin === 'ai' ? 'AI 提取' : '手动添加'}
                  </span>
                </span>
                <button
                  type="button"
                  className="sf-ib"
                  aria-label={`删除 ${term.source}`}
                  title="删除术语"
                  onClick={() => void deleteGlossaryTerm(term.id)}
                >
                  <Trash2 size={15} />
                </button>
              </div>
            ))
          )}
        </div>

        {/* AI Extracted Term Review Banner */}
        {suggestions.length > 0 && (
          <div className="sf-card mt-3 overflow-hidden sf-fade-in">
            <div className="p-4 flex items-center gap-3">
              <Sparkles size={18} style={{ color: 'var(--ac2)' }} className="flex-none" />
              <div className="min-w-0">
                <div className="font-medium">
                  AI 从「{suggestions[0].projectName}」中发现 {suggestions.length} 个新术语
                </div>
                <div className="text-[12.5px] mt-0.5 truncate" style={{ color: 'var(--mu)' }}>
                  {suggestions.map((s) => `${s.source}（${s.target}）`).join('、')}
                </div>
              </div>
              <button
                type="button"
                className="sf-btn sf-btn-ghost ml-auto flex-none"
                onClick={() => setReviewExpanded((v) => !v)}
              >
                {reviewExpanded ? '收起' : '逐个确认'}
              </button>
            </div>

            {reviewExpanded && (
              <div className="border-t divide-y" style={{ borderColor: 'var(--bd)' }}>
                {suggestions.map((sug) => (
                  <div
                    key={sug.id}
                    className="px-5 py-3 flex items-center gap-4"
                    style={{ background: 'var(--s2)' }}
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <span className="font-medium">{sug.source}</span>
                        <span style={{ color: 'var(--fa)' }}>→</span>
                        <span style={{ color: 'var(--ac2)' }} className="font-medium">
                          {sug.target}
                        </span>
                      </div>
                      {sug.context && (
                        <div className="text-[12px] mt-0.5 truncate" style={{ color: 'var(--mu)' }}>
                          上下文：{sug.context}
                        </div>
                      )}
                    </div>
                    <div className="flex items-center gap-1.5 flex-none">
                      <button
                        type="button"
                        className="sf-btn sf-btn-primary h-7 text-[12px]"
                        onClick={() => void acceptGlossarySuggestion(sug.id)}
                      >
                        <Check size={13} />
                        采纳
                      </button>
                      <button
                        type="button"
                        className="sf-btn sf-btn-quiet h-7 text-[12px]"
                        onClick={() => dismissGlossarySuggestion(sug.id)}
                      >
                        忽略
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>

      {/* Add Term Modal */}
      {addModalOpen && (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center p-4"
          style={{ background: 'rgba(0,0,0,0.5)', backdropFilter: 'blur(3px)' }}
          onClick={(e) => {
            if (e.target === e.currentTarget) setAddModalOpen(false);
          }}
        >
          <div className="sf-popover sf-pop-in w-[440px] max-w-full p-5">
            <div className="flex items-center justify-between mb-3">
              <div className="font-semibold text-[15px]">添加术语</div>
              <button type="button" className="sf-ib" onClick={() => setAddModalOpen(false)}>
                <X size={16} />
              </button>
            </div>

            <div className="flex flex-col gap-3">
              <div>
                <label className="text-[12px] block mb-1" style={{ color: 'var(--mu)' }}>
                  原文
                </label>
                <input
                  autoFocus
                  value={sourceDraft}
                  onChange={(e) => setSourceDraft(e.target.value)}
                  placeholder="例如：graupel"
                  className="sf-input w-full"
                />
              </div>

              <div>
                <label className="text-[12px] block mb-1" style={{ color: 'var(--mu)' }}>
                  译文
                </label>
                <input
                  value={targetDraft}
                  disabled={doNotTranslate}
                  onChange={(e) => setTargetDraft(e.target.value)}
                  placeholder={doNotTranslate ? '保留原文不翻译' : '例如：霰（霰粒）'}
                  className="sf-input w-full"
                />
              </div>

              <div className="flex items-center justify-between pt-1">
                <label className="flex items-center gap-2 text-[12.5px] cursor-pointer">
                  <input
                    type="checkbox"
                    checked={doNotTranslate}
                    onChange={(e) => setDoNotTranslate(e.target.checked)}
                    className="accent-[var(--ac)]"
                  />
                  保留原文不翻译
                </label>

                <select
                  value={scopeDraft}
                  onChange={(e) => setScopeDraft(e.target.value)}
                  className="sf-input h-8 text-[12.5px]"
                >
                  <option value="global" style={{ background: 'var(--s1)' }}>
                    作用范围：全局
                  </option>
                  <option value="proj-lightning" style={{ background: 'var(--s1)' }}>
                    作用范围：本项目
                  </option>
                </select>
              </div>
            </div>

            <div className="flex justify-end gap-2 mt-5">
              <button
                type="button"
                className="sf-btn sf-btn-ghost"
                onClick={() => setAddModalOpen(false)}
              >
                取消
              </button>
              <button
                type="button"
                className="sf-btn sf-btn-primary"
                onClick={() => void handleAddTerm()}
              >
                保存术语
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
