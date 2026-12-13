export function formatDuration(seconds: number): string {
  const safe = Math.max(0, Math.floor(seconds));
  const h = Math.floor(safe / 3600);
  const m = Math.floor((safe % 3600) / 60);
  const s = safe % 60;
  if (h > 0) {
    return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
  }
  return `${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
}

export function formatShortTime(seconds: number, decimals = 1): string {
  const safe = Math.max(0, seconds);
  const m = Math.floor(safe / 60);
  const s = safe % 60;
  const sStr = decimals > 0 ? s.toFixed(decimals).padStart(3 + decimals, '0') : String(Math.floor(s)).padStart(2, '0');
  return `${String(m).padStart(2, '0')}:${sStr}`;
}

export function formatSrtTime(seconds: number): string {
  const safe = Math.max(0, seconds);
  const h = Math.floor(safe / 3600);
  const m = Math.floor((safe % 3600) / 60);
  const s = safe % 60;
  const whole = Math.floor(s);
  const ms = Math.round((s - whole) * 1000);
  return `${String(h).padStart(2, '0')}:${String(m).padStart(2, '0')}:${String(whole).padStart(2, '0')},${String(ms).padStart(3, '0')}`;
}

export function formatEta(etaSec: number | null): string {
  if (etaSec === null) return '计算中';
  if (etaSec <= 0) return '即将完成';
  const m = Math.floor(etaSec / 60);
  const s = etaSec % 60;
  if (m === 0) return `剩余约 ${s} 秒`;
  return `剩余约 ${m} 分 ${String(s).padStart(2, '0')} 秒`;
}

export const LANG_LABELS: Record<string, string> = {
  auto: '自动检测',
  en: '英语',
  'zh-CN': '简体中文',
  'zh-TW': '繁体中文',
  ja: '日语',
  ko: '韩语',
  fr: '法语',
  de: '德语',
  es: '西班牙语',
};

export function langLabel(code: string): string {
  return LANG_LABELS[code] ?? code;
}

export function shortLangPair(src: string, dst: string, bilingual: boolean): string {
  const sMap: Record<string, string> = { auto: '自动', en: '英', 'zh-CN': '中', 'zh-TW': '繁', ja: '日', ko: '韩' };
  const s = sMap[src] ?? src;
  const d = sMap[dst] ?? dst;
  return `${s} → ${d}${bilingual ? ' · 双语' : ''}`;
}
