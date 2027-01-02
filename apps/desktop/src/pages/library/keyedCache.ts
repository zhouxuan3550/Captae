// 按 key 隔离订阅的轻量缓存（给波形、胶片条、网站字幕共用，避免任意单条更新触发全网格重渲）
export type Cached<T> = T | "loading" | "err";

const noopSub = () => undefined;

export function createKeyedCache<T>() {
  const m = new Map<string, Cached<T>>();
  const keySubs = new Map<string, Set<() => void>>();
  const notifyKey = (k: string) => {
    const s = keySubs.get(k);
    if (s) s.forEach((f) => f());
  };
  return {
    get: (k: string) => (k ? m.get(k) : undefined),
    set(k: string, v: Cached<T>) {
      m.set(k, v);
      notifyKey(k);
    },
    drop(prefix: string) {
      const touched = new Set<string>();
      for (const k of [...m.keys()]) {
        if (k.startsWith(prefix)) {
          m.delete(k);
          touched.add(k);
        }
      }
      for (const k of keySubs.keys()) {
        if (k.startsWith(prefix)) touched.add(k);
      }
      touched.forEach(notifyKey);
    },
    subscribeKey(k: string, f: () => void) {
      if (!k) return noopSub;
      let s = keySubs.get(k);
      if (!s) {
        s = new Set();
        keySubs.set(k, s);
      }
      s.add(f);
      return () => {
        s!.delete(f);
        if (s!.size === 0) keySubs.delete(k);
      };
    },
  };
}
