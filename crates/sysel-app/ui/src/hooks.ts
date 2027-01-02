import { listen } from '@tauri-apps/api/event';
import { createContext, useCallback, useContext, useEffect, useRef, useState } from 'react';

import { type Settings, type Status, api } from './api.ts';

/** Loads something, and again whenever `key` changes. The old value stays visible. */
export function useLoad<T>(load: () => Promise<T>, key: unknown = null) {
  const [value, setValue] = useState<T>();
  const [error, setError] = useState<string>();
  const latest = useRef(load);
  latest.current = load;
  // Answers may overtake each other. Only the last question counts.
  const question = useRef(0);

  const reload = useCallback(async () => {
    question.current += 1;
    const mine = question.current;
    try {
      const value = await latest.current();
      if (mine === question.current) {
        setValue(value);
        setError(undefined);
      }
    } catch (error) {
      if (mine === question.current) setError(String(error));
    }
  }, []);

  useEffect(() => {
    void reload();
  }, [reload, key]);

  return { value, error, reload };
}

/** Runs actions one at a time and keeps the error of the last one. */
export function useAction() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const run = useCallback(async (action: () => Promise<unknown>): Promise<boolean> => {
    setBusy(true);
    setError(undefined);
    try {
      await action();
      return true;
    } catch (error) {
      setError(String(error));
      return false;
    } finally {
      setBusy(false);
    }
  }, []);
  return { busy, error, run };
}

/** The state of the app, always current. */
export function useStatus(): Status | undefined {
  const [status, setStatus] = useState<Status>();
  useEffect(() => {
    let news = false;
    const stop = listen<Status>('status', (event) => {
      news = true;
      setStatus(event.payload);
    });
    // Only ask once nothing can be missed, and never replace news with the answer.
    void stop
      .then(() => api.status())
      .then((status) => {
        if (!news) setStatus(status);
      });
    return () => void stop.then((stop) => stop());
  }, []);
  return status;
}

/** The page is the part of the address after `#`, so that links and Back work. */
export function usePage(): string {
  const [page, setPage] = useState(() => location.hash.slice(1));
  useEffect(() => {
    const changed = () => {
      setPage(location.hash.slice(1));
      scrollTo(0, 0);
    };
    addEventListener('hashchange', changed);
    const stop = listen<string>('go', (event) => {
      location.hash = event.payload;
    });
    return () => {
      removeEventListener('hashchange', changed);
      void stop.then((stop) => stop());
    };
  }, []);
  return page;
}

interface AppState {
  settings: Settings;
  status: Status;
  /** Loads the settings again after a change. */
  reload: () => Promise<void>;
  /**
   * Asks for the settings password if it is needed. Returns whether the settings
   * can be changed. Pages for setting up need not ask, as they are hidden till then.
   */
  unlock: () => Promise<boolean>;
  /** Confirms something in a few words, such as `Saved`. They go away by themselves. */
  say: (words: string) => void;
}

export const AppContext = createContext<AppState | undefined>(undefined);

export function useApp(): AppState {
  const app = useContext(AppContext);
  if (!app) throw new Error('useApp needs an AppContext');
  return app;
}
