'use client';

type CacheEntry = {
  expiresAt: number;
  promise: Promise<unknown>;
};

const cache = new Map<string, CacheEntry>();

// Dispatched on window whenever a poll discovers the SIWS session cookie has
// expired (401 from the auth middleware). AuthGate listens for this to drop
// back to the lock screen with an explicit reason, instead of every widget
// just silently rendering the empty-data shape a 401 body happens to parse as.
export const SESSION_EXPIRED_EVENT = 'meridian:session-expired';

export const cachedJson = async <T,>(url: string, ttlMs: number): Promise<T> => {
  const now = Date.now();
  const existing = cache.get(url);
  if (existing && existing.expiresAt > now) return existing.promise as Promise<T>;

  const promise = fetch(url, { cache: 'no-store' }).then((response) => {
    if (response.status === 401) {
      if (typeof window !== 'undefined') {
        window.dispatchEvent(new CustomEvent(SESSION_EXPIRED_EVENT));
      }
      throw new Error('unauthorized');
    }
    if (!response.ok) {
      throw new Error(`request failed: ${response.status}`);
    }
    return response.json();
  });
  cache.set(url, { expiresAt: now + ttlMs, promise });

  try {
    return await promise as T;
  } catch (error) {
    cache.delete(url);
    throw error;
  }
};
