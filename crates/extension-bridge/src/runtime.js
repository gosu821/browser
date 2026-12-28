// Lớp `chrome.*` tối thiểu cho content script, chạy trong JavaScript world riêng của tiện ích.
function installRuntime({ id, manifest, messages, storage }) {
  if (globalThis.chrome && globalThis.chrome.runtime && globalThis.chrome.runtime.id === id) {
    return globalThis.chrome;
  }

  const send = (command) =>
    globalThis.webkit.messageHandlers.oxideExtension.postMessage(id + '\n' + JSON.stringify(command));

  const createEvent = () => {
    const listeners = new Set();
    return {
      addListener: (listener) => { listeners.add(listener); },
      removeListener: (listener) => { listeners.delete(listener); },
      hasListener: (listener) => listeners.has(listener),
      hasListeners: () => listeners.size > 0,
      dispatch: (...args) => listeners.forEach((listener) => listener(...args)),
    };
  };

  // API của Chrome nhận callback hoặc trả Promise tùy theo tham số cuối.
  const settle = (callback, value) => {
    if (typeof callback === 'function') queueMicrotask(() => callback(value));
    else return Promise.resolve(value);
  };

  const onChanged = createEvent();
  const createArea = (name, persistent) => {
    const data = new Map(Object.entries(storage[name] || {}));
    const notify = (changes) => {
      if (Object.keys(changes).length > 0) onChanged.dispatch(changes, name);
    };
    const copy = (value) => (value === undefined ? undefined : JSON.parse(JSON.stringify(value)));
    return {
      get(keys, callback) {
        if (typeof keys === 'function') [keys, callback] = [null, keys];
        const result = {};
        const pick = (key, fallback) => {
          const value = data.has(key) ? copy(data.get(key)) : fallback;
          if (value !== undefined) result[key] = value;
        };
        if (keys == null) data.forEach((_, key) => pick(key));
        else if (typeof keys === 'string') pick(keys);
        else if (Array.isArray(keys)) keys.forEach((key) => pick(key));
        else Object.entries(keys).forEach(([key, fallback]) => pick(key, fallback));
        return settle(callback, result);
      },
      set(items, callback) {
        const stored = copy(items);
        const changes = {};
        for (const [key, newValue] of Object.entries(stored)) {
          changes[key] = { oldValue: data.get(key), newValue };
          data.set(key, newValue);
        }
        if (persistent) send({ type: 'set', area: name, items: stored });
        notify(changes);
        return settle(callback);
      },
      remove(keys, callback) {
        const removed = [].concat(keys);
        const changes = {};
        for (const key of removed) {
          if (data.has(key)) changes[key] = { oldValue: data.get(key) };
          data.delete(key);
        }
        if (persistent) send({ type: 'remove', area: name, keys: removed });
        notify(changes);
        return settle(callback);
      },
      clear(callback) {
        const changes = {};
        data.forEach((oldValue, key) => { changes[key] = { oldValue }; });
        data.clear();
        if (persistent) send({ type: 'clear', area: name });
        notify(changes);
        return settle(callback);
      },
    };
  };

  const noReceiver = 'Could not establish connection. Receiving end does not exist.';
  const runtime = {
    id,
    lastError: undefined,
    getManifest: () => manifest,
    getURL: (path) => 'chrome-extension://' + id + '/' + String(path).replace(/^\//, ''),
    onMessage: createEvent(),
    onConnect: createEvent(),
    // Không có phần nền để nhận tin: báo đúng lỗi mà Chrome báo khi không có bên nhận.
    sendMessage(...args) {
      const callback = args[args.length - 1];
      if (typeof callback !== 'function') return Promise.reject(new Error(noReceiver));
      queueMicrotask(() => {
        runtime.lastError = { message: noReceiver };
        try { callback(); } finally { runtime.lastError = undefined; }
      });
    },
  };

  return {
    runtime,
    storage: {
      local: createArea('local', true),
      sync: createArea('sync', true),
      session: createArea('session', false),
      onChanged,
    },
    i18n: {
      getUILanguage: () => navigator.language,
      getMessage(name, substitutions) {
        const values = substitutions === undefined ? [] : [].concat(substitutions);
        return (messages[String(name).toLowerCase()] || '')
          .replace(/\$(\d)/g, (_, index) => values[index - 1] ?? '')
          .replace(/\$\$/g, '$');
      },
    },
  };
}

// Stylesheet dựng bằng API không bị `style-src` trong CSP của trang chặn.
function applyStyles(css) {
  if (!css) return;
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(css);
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
}
