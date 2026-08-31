'use client';

import { useEffect, useState, type ReactNode } from 'react';
import { LockScreen } from './LockScreen';
import { SESSION_EXPIRED_EVENT } from '../../lib/clientCache';

// Gates the dashboard behind SIWS login. Checks the session on mount; shows the
// lock screen until authenticated. (API routes are independently protected by
// middleware, so this is the UX layer — the data/control endpoints stay locked
// regardless.)
export const AuthGate = ({ children }: { children: ReactNode }) => {
  const [state, setState] = useState<'checking' | 'locked' | 'authed'>('checking');
  const [reason, setReason] = useState<string | undefined>(undefined);

  const check = async () => {
    try {
      const res = await fetch('/api/auth/me', { cache: 'no-store' });
      const data = await res.json();
      setState(data?.authed ? 'authed' : 'locked');
    } catch {
      setState('locked');
    }
  };

  useEffect(() => {
    check();
  }, []);

  // The session cookie lasts 12h; the tab is usually left open far longer.
  // Any widget's poll can discover mid-session that it has expired (401), and
  // used to just sit there silently — cachedJson() dispatches this the moment
  // that happens so the dashboard drops back to a lock screen with an
  // explicit reason instead of looking frozen/stale forever.
  useEffect(() => {
    const onExpired = () => {
      setReason('Session expired — please log in again.');
      setState('locked');
    };
    window.addEventListener(SESSION_EXPIRED_EVENT, onExpired);
    return () => window.removeEventListener(SESSION_EXPIRED_EVENT, onExpired);
  }, []);

  if (state === 'checking') {
    return <div className="lock-screen"><div className="lock-checking">Unlocking…</div></div>;
  }
  if (state === 'locked') {
    return (
      <LockScreen
        reason={reason}
        onAuthed={() => {
          setReason(undefined);
          setState('authed');
        }}
      />
    );
  }
  return <>{children}</>;
};
