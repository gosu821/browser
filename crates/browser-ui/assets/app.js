'use strict';
(() => {
  // ---------------------------------------------------------------- Liên lạc với lõi

  const send = (message) => window.ipc.postMessage(JSON.stringify(message));
  const run = (type, fields = {}) => send({ type: 'command', command: { type, ...fields } });
  const openMenu = (menu, x, y) => send({ type: 'menu', menu, x, y });

  let lastRequest = 0;
  const pending = new Map();
  const request = (type, fields = {}) =>
    new Promise((resolve, reject) => {
      const id = ++lastRequest;
      pending.set(id, { resolve, reject });
      send({ type: 'request', id, query: { type, ...fields } });
    });
  const settle = (id, outcome, value) => {
    pending.get(id)?.[outcome](value);
    pending.delete(id);
  };

  // ---------------------------------------------------------------- Dựng DOM

  const $ = (id) => document.getElementById(id);

  // Chỉ gán thuộc tính và văn bản, không bao giờ phân tích HTML: tiêu đề và URL đến từ web.
  const h = (tag, props = {}, ...children) => {
    const [name, ...classes] = tag.split('.');
    const element = document.createElement(name || 'div');
    if (classes.length) element.className = classes.join(' ');
    for (const [key, value] of Object.entries(props)) {
      if (value === undefined || value === null || value === false) continue;
      if (key.startsWith('on')) element.addEventListener(key.slice(2), value);
      else if (key in element && key !== 'list') element[key] = value;
      else element.setAttribute(key, value === true ? '' : value);
    }
    element.append(...children.flat().filter((child) => child !== null && child !== undefined && child !== false));
    return element;
  };

  const ICONS = {
    back: 'M15 5l-7 7 7 7',
    forward: 'M9 5l7 7-7 7',
    reload: 'M20 12a8 8 0 1 1-2.6-5.9M20 4v5h-5',
    stop: 'M6 6l12 12M18 6L6 18',
    plus: 'M12 5v14M5 12h14',
    star: 'M12 4l2.5 5.1 5.6.8-4 4 .9 5.6-5-2.7-5 2.7.9-5.6-4-4 5.6-.8z',
    lock: 'M7 11V8a5 5 0 0 1 10 0v3M6 11h12v9H6z',
    warning: 'M12 4l9 16H3zM12 10v4M12 17.2v.1',
    search: 'M11 4a7 7 0 1 1 0 14 7 7 0 0 1 0-14M16 16l5 5',
    globe: 'M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18M3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18',
    history: 'M4 12a8 8 0 1 0 2.4-5.7M4 4v4h4M12 8v4l3 2',
    download: 'M12 4v11M7 10.5l5 5 5-5M5 20h14',
    menu: 'M12 5.5v.1M12 12v.1M12 18.5v.1',
    key: 'M15 4a5 5 0 1 1-3.6 8.4L5 19v2h3v-2h2v-2h2l1.4-1.6M16.5 7.5v.1',
    shield: 'M12 3l7 3v5c0 5-3 8.5-7 10-4-1.5-7-5-7-10V6z',
    chipset: 'M7 7h10v10H7zM10 3v4M14 3v4M10 17v4M14 17v4M3 10h4M3 14h4M17 10h4M17 14h4',
    folder: 'M3 6h6l2 2h10v11H3z',
    tab: 'M4 6h16v13H4zM4 10h16',
    more: 'M6 5l6 7-6 7M13 5l6 7-6 7',
    app: 'M12 4a8 8 0 1 1 0 16 8 8 0 0 1 0-16',
    sad: 'M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18M8.5 9.5v.1M15.5 9.5v.1M8.5 16c2-2 5-2 7 0',
  };
  const icon = (name, className = '') => {
    const SVG = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(SVG, 'svg');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('aria-hidden', 'true');
    if (className) svg.setAttribute('class', className);
    const path = document.createElementNS(SVG, 'path');
    path.setAttribute('d', ICONS[name]);
    if (name === 'menu') svg.style.strokeWidth = 3;
    svg.append(path);
    return svg;
  };
  const favicon = (source, fallback = 'globe') =>
    source ? h('img.favicon', { src: source, alt: '', draggable: false }) : icon(fallback, 'favicon');

  // Cập nhật danh sách theo khóa: phần tử không đổi được giữ nguyên nên con trỏ chuột,
  // tiêu điểm và cú bấm đang dở không bị mất.
  const syncList = (container, items, keyOf, create, update) => {
    const old = new Map([...container.children].map((element) => [element.dataset.key, element]));
    items.forEach((item, index) => {
      const key = String(keyOf(item));
      let element = old.get(key);
      old.delete(key);
      if (!element) {
        element = create(item);
        element.dataset.key = key;
      }
      update?.(element, item);
      if (container.children[index] !== element) container.insertBefore(element, container.children[index] ?? null);
    });
    for (const element of old.values()) element.remove();
  };

  // Kéo thả để sắp xếp lại các phần tử nằm ngang.
  const sortable = (container, selector, { onDrop, onPress = () => {} }) => {
    container.addEventListener('pointerdown', (event) => {
      const item = event.target.closest(selector);
      if (!item || event.button !== 0 || event.target.closest('.tab-close')) return;
      onPress(item);
      const items = [...container.querySelectorAll(selector)];
      const from = items.indexOf(item);
      const boxes = items.map((element) => element.getBoundingClientRect());
      const width = boxes[from].width;
      let to = from;
      let dragging = false;

      const move = (moved) => {
        const offset = moved.clientX - event.clientX;
        if (!dragging && Math.abs(offset) < 6) return;
        if (!dragging) {
          dragging = true;
          container.classList.add('sorting');
          item.classList.add('dragging');
        }
        const center = boxes[from].left + width / 2 + offset;
        to = boxes.filter((box, index) => index !== from && box.left + box.width / 2 < center).length;
        items.forEach((element, index) => {
          const shift = index > from && index <= to ? -width : index < from && index >= to ? width : 0;
          element.style.transform = `translateX(${index === from ? offset : shift}px)`;
        });
      };
      const finish = (ended) => {
        window.removeEventListener('pointermove', move);
        window.removeEventListener('pointerup', finish);
        window.removeEventListener('pointercancel', finish);
        if (!dragging) return;
        container.classList.remove('sorting');
        item.classList.remove('dragging');
        items.forEach((element) => (element.style.transform = ''));
        if (ended.type === 'pointerup') {
          // Cú thả chuột sinh ra một `click` mà người dùng không chủ ý.
          window.addEventListener('click', (click) => click.stopPropagation(), { capture: true, once: true });
          setTimeout(() => window.dispatchEvent(new Event('sorted')), 0);
          if (to !== from) onDrop(item, to);
        }
      };
      window.addEventListener('pointermove', move);
      window.addEventListener('pointerup', finish);
      window.addEventListener('pointercancel', finish);
    });
  };

  // ---------------------------------------------------------------- Định dạng

  const bytes = (value) => {
    if (value === null || value === undefined) return '–';
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    let unit = 0;
    while (value >= 1024 && unit < units.length - 1) {
      value /= 1024;
      unit += 1;
    }
    return `${value.toLocaleString('vi-VN', { maximumFractionDigits: unit > 2 ? 1 : 0 })} ${units[unit]}`;
  };
  const clock = new Intl.DateTimeFormat('vi-VN', { hour: '2-digit', minute: '2-digit' });
  const day = new Intl.DateTimeFormat('vi-VN', { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' });
  const dayName = (ms) => {
    const name = day.format(ms);
    return name === day.format(Date.now()) ? `Hôm nay – ${name}` : name;
  };
  const host = (url) => {
    try {
      return new URL(url).host.replace(/^www\./, '') || url;
    } catch {
      return url;
    }
  };

  // ---------------------------------------------------------------- Trạng thái

  const state = {
    tabs: { active: null, items: [] },
    icons: {},
    page: null,
    bookmarksBar: { visible: false, items: [] },
    infobar: null,
    downloads: { running: 0, progress: null },
    memory: { total: 0, saved: 0, asleep: 0 },
    import: { running: false, current: null, report: null },
    revisions: {},
    window: { incognito: false, canReopen: false },
  };

  let toastTimer;
  const toast = (message) => {
    $('toast').textContent = message;
    $('toast').title = message;
    $('toast').hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => ($('toast').hidden = true), 5000);
  };
  const guarded = (promise) => promise.catch((error) => toast(String(error)));

  // ---------------------------------------------------------------- Dải thẻ

  const tabOf = (element) => Number(element.dataset.key);

  const createTab = (tab) =>
    h(
      '.tab',
      {
        role: 'tab',
        onauxclick: (event) => event.button === 1 && run('closeTab', { tab: tab.id }),
        oncontextmenu: (event) => {
          event.preventDefault();
          openMenu({ type: 'tab', tab: tab.id }, event.clientX, event.clientY);
        },
      },
      h('span.tab-icon'),
      h('span.tab-title'),
      h('span.tab-memory', { 'aria-hidden': 'true' }),
      h('button.tab-close', { title: 'Đóng thẻ (Ctrl+W)', 'aria-label': 'Đóng thẻ', tabIndex: -1,
        onclick: () => run('closeTab', { tab: tab.id }) }, icon('stop')),
    );

  const updateTab = (element, tab) => {
    const active = tab.id === state.tabs.active;
    element.setAttribute('aria-selected', active);
    element.classList.toggle('pinned', tab.pinned);
    element.classList.toggle('asleep', tab.asleep);
    const details = tab.asleep
      ? tab.saved ? `Đang ngủ đông, tiết kiệm ${bytes(tab.saved)}` : tab.suspended ? 'Đang ngủ đông' : 'Chưa tải'
      : tab.memory ? `Đang dùng ${bytes(tab.memory)}` : '';
    element.title = [tab.title, details].filter(Boolean).join('\n');
    element.children[1].textContent = tab.title;

    // Nhãn RAM: số đã tiết kiệm khi ngủ, số đang dùng khi chạy.
    const amount = tab.asleep
      ? tab.saved ? `−${bytes(tab.saved)}` : ''
      : tab.memory ? bytes(tab.memory) : '';
    const meter = element.children[2];
    meter.textContent = amount;
    meter.hidden = !amount;
    meter.classList.toggle('saved', tab.asleep);
    element.classList.toggle('metered', Boolean(amount));

    const source = state.icons[tab.id];
    const kind = tab.loading ? 'loading' : source ?? (tab.url.startsWith('oxide:') ? 'app' : 'globe');
    if (element.dataset.icon !== kind) {
      element.dataset.icon = kind;
      element.children[0].replaceChildren(tab.loading ? h('.spinner') : favicon(source, kind));
    }
  };

  let shownTab = null;
  const renderTabs = () => {
    if ($('tabs').classList.contains('sorting')) return;
    syncList($('tabs'), state.tabs.items, (tab) => tab.id, createTab, updateTab);
    if (shownTab !== state.tabs.active) {
      shownTab = state.tabs.active;
      $('tabs').querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    }
  };
  window.addEventListener('sorted', renderTabs);
  sortable($('tabs'), '.tab', {
    onPress: (element) => run('activateTab', { tab: tabOf(element) }),
    onDrop: (element, index) => run('moveTab', { tab: tabOf(element), index }),
  });
  $('tabs').addEventListener('wheel', (event) => ($('tabs').scrollLeft += event.deltaY || event.deltaX), { passive: true });
  $('strip-space').addEventListener('dblclick', () => run('newTab'));
  $('new-tab').append(icon('plus'));
  $('new-tab').addEventListener('click', () => run('newTab'));

  // ---------------------------------------------------------------- Omnibox

  const address = $('address');
  let suggestions = [];
  let selected = -1;
  let suggestionTicket = 0;
  let edited = false;

  const shownAddress = () => (state.page && state.page.internal !== 'newtab' ? state.page.url : '');

  const closeSuggestions = () => {
    suggestionTicket += 1;
    if ($('suggestions').hidden) return;
    $('suggestions').hidden = true;
    address.setAttribute('aria-expanded', 'false');
    suggestions = [];
    selected = -1;
    send({ type: 'overlay', height: 0 });
  };

  const choose = (suggestion, disposition = 'currentTab') => {
    closeSuggestions();
    edited = false;
    address.blur();
    if (suggestion.tab !== null) run('activateTab', { tab: suggestion.tab });
    else run('openUrl', { url: suggestion.url, disposition });
  };

  const KINDS = { search: ['search', 'Tìm kiếm'], url: ['globe', ''], bookmark: ['star', 'Dấu trang'], history: ['history', ''], openTab: ['tab', 'Chuyển sang thẻ này'] };

  const renderSuggestions = () => {
    const list = $('suggestions');
    list.style.setProperty('--inset', `${Math.max($('omnibox').offsetLeft - 8, 0)}px`);
    list.replaceChildren(
      ...suggestions.map((suggestion, index) => {
        const [fallback, note] = KINDS[suggestion.kind];
        return h(
          '.suggestion',
          {
            role: 'option',
            id: `suggestion-${index}`,
            'aria-selected': String(index === selected),
            // `mousedown` chạy trước khi ô nhập mất tiêu điểm và đóng danh sách.
            onmousedown: (event) => {
              event.preventDefault();
              if (event.button < 2) choose(suggestion, event.button === 1 || event.ctrlKey ? 'backgroundTab' : 'currentTab');
            },
          },
          favicon(suggestion.favicon, fallback),
          h('b', {}, suggestion.title || suggestion.url),
          suggestion.kind !== 'search' && suggestion.title && h('small', {}, suggestion.url),
          note && h('em', {}, note),
        );
      }),
    );
    list.hidden = false;
    address.setAttribute('aria-expanded', 'true');
    if (selected >= 0) address.setAttribute('aria-activedescendant', `suggestion-${selected}`);
    else address.removeAttribute('aria-activedescendant');
    send({ type: 'overlay', height: list.offsetTop + list.offsetHeight });
  };

  const suggest = async () => {
    const input = address.value.trim();
    const ticket = ++suggestionTicket;
    if (!input) return closeSuggestions();
    const found = await request('suggest', { input });
    // Người dùng có thể đã gõ tiếp trong lúc chờ.
    if (ticket !== suggestionTicket || document.activeElement !== address) return;
    suggestions = found;
    selected = -1;
    if (found.length) renderSuggestions();
    else closeSuggestions();
  };

  address.addEventListener('input', () => {
    edited = true;
    guarded(suggest());
  });
  address.addEventListener('focus', () => setTimeout(() => address.select(), 0));
  // Bàn phím đã sang trang web: WebKit vẫn coi ô địa chỉ là đang có tiêu điểm.
  window.addEventListener('blur', () => address.blur());
  address.addEventListener('blur', () => {
    closeSuggestions();
    if (!edited) address.value = shownAddress();
  });
  address.addEventListener('keydown', (event) => {
    // Bộ gõ tiếng Việt đang ghép dấu: Enter và mũi tên thuộc về bộ gõ.
    if (event.isComposing) return;
    if (event.key === 'Enter') {
      event.preventDefault();
      const input = address.value;
      if (selected >= 0) return choose(suggestions[selected], event.altKey ? 'foregroundTab' : 'currentTab');
      if (!input.trim()) return;
      closeSuggestions();
      edited = false;
      address.blur();
      run('navigate', { input });
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      if (!suggestions.length) return;
      event.preventDefault();
      const count = suggestions.length;
      const step = event.key === 'ArrowDown' ? 1 : -1;
      selected = selected < 0 ? (step > 0 ? 0 : count - 1) : (selected + step + count) % count;
      renderSuggestions();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      if (!$('suggestions').hidden) return closeSuggestions();
      edited = false;
      address.value = shownAddress();
      address.blur();
      send({ type: 'focusPage' });
    }
  });

  // ---------------------------------------------------------------- Thanh công cụ

  $('back').append(icon('back'));
  $('forward').append(icon('forward'));
  $('fill').append(icon('key'));
  $('star').append(icon('star'));
  $('menu').append(icon('menu'));
  $('back').addEventListener('click', () => run('goBack'));
  $('forward').addEventListener('click', () => run('goForward'));
  $('reload').addEventListener('click', (event) => run(state.page?.loading ? 'stop' : 'reload', state.page?.loading ? {} : { bypassCache: event.shiftKey }));
  $('zoom').addEventListener('click', () => run('resetZoom'));
  $('star').addEventListener('click', () => run('toggleBookmark'));
  $('shield').addEventListener('click', () => run('toggleSiteAds'));
  $('ram').addEventListener('click', () => run('openPage', { page: 'memory' }));
  $('downloads').addEventListener('click', () => run('openPage', { page: 'downloads' }));
  const below = (element) => {
    const box = element.getBoundingClientRect();
    return [box.left, box.bottom + 2];
  };
  $('fill').addEventListener('click', () => openMenu({ type: 'fill' }, ...below($('fill'))));
  $('menu').addEventListener('click', () => openMenu({ type: 'main' }, ...below($('menu'))));

  let addressTab = null;
  let addressUrl = '';
  const renderToolbar = () => {
    const page = state.page;
    if (!page) return;
    const web = !page.internal;
    $('back').disabled = !page.canGoBack;
    $('forward').disabled = !page.canGoForward;
    $('reload').replaceChildren(icon(page.loading ? 'stop' : 'reload'));
    const reloadName = page.loading ? 'Dừng tải' : 'Tải lại (Ctrl+R)';
    $('reload').title = reloadName;
    $('reload').setAttribute('aria-label', reloadName);
    $('reload').disabled = !web;

    // Không ghi đè những gì người dùng đang gõ, trừ khi họ đã sang thẻ khác, hoặc bỏ dở việc
    // gõ rồi trang chuyển sang địa chỉ mới.
    const leftBehind = addressUrl !== page.url && document.activeElement !== address;
    if (addressTab !== state.tabs.active || leftBehind) {
      edited = false;
      closeSuggestions();
    }
    addressTab = state.tabs.active;
    addressUrl = page.url;
    if (!edited) {
      const shown = shownAddress();
      if (address.value !== shown) address.value = shown;
    }
    $('site-icon').replaceChildren(icon(!web ? 'search' : page.secure ? 'lock' : 'warning'));
    $('site-icon').className = web && !page.secure ? 'insecure' : '';
    $('site-icon').title = !web ? '' : page.secure ? 'Kết nối được mã hóa' : 'Kết nối không được mã hóa';

    $('zoom').hidden = page.zoom === 1;
    $('zoom').textContent = `${Math.round(page.zoom * 100)}%`;
    $('fill').hidden = !web || !(page.logins || page.hasAddresses);
    $('star').hidden = !web;
    $('star').classList.toggle('on', page.bookmarked);
    $('star').title = page.bookmarked ? 'Bỏ dấu trang (Ctrl+D)' : 'Lưu dấu trang (Ctrl+D)';
    $('star').setAttribute('aria-label', $('star').title);

    $('shield').hidden = !page.site;
    $('shield').classList.toggle('on', page.blocksAds);
    $('shield').replaceChildren(icon('shield'), h('span', {}, page.blocksAds ? String(page.blocked || '') : 'Tắt'));
    $('shield').title = page.blocksAds
      ? `Đang chặn quảng cáo trên ${page.site}. Bấm để tắt cho trang này.`
      : `Không chặn quảng cáo trên ${page.site}. Bấm để bật.`;
  };

  const renderMemoryChip = () => {
    const { total, saved, asleep } = state.memory;
    $('ram').replaceChildren(icon('chipset'), h('span', {}, total ? bytes(total) : '…'), saved ? h('span.saved', {}, `−${bytes(saved)}`) : '');
    $('ram').title = `Trình duyệt đang dùng ${bytes(total)}\n${asleep} thẻ không chiếm RAM${saved ? `, tiết kiệm ${bytes(saved)}` : ''}`;
  };

  const renderDownloadsButton = () => {
    const { running, progress } = state.downloads;
    const ring = running ? h('span.ring') : null;
    ring?.style.setProperty('--progress', `${Math.round((progress ?? 0.15) * 100)}%`);
    $('downloads').replaceChildren(icon('download'), ring ?? '');
  };

  // ---------------------------------------------------------------- Thanh dấu trang

  const createBookmark = (bookmark) =>
    h(
      'button.bookmark',
      {
        title: bookmark.url ? `${bookmark.title}\n${bookmark.url}` : bookmark.title,
        onclick: (event) => {
          if (!bookmark.url) return openMenu({ type: 'bookmarkFolder', id: bookmark.id }, ...below(event.currentTarget));
          run('openUrl', { url: bookmark.url, disposition: event.ctrlKey ? 'backgroundTab' : 'currentTab' });
        },
        onauxclick: (event) => {
          if (event.button !== 1) return;
          if (bookmark.url) run('openUrl', { url: bookmark.url, disposition: 'backgroundTab' });
          else run('openBookmarkFolder', { id: bookmark.id });
        },
        oncontextmenu: (event) => {
          event.preventDefault();
          openMenu({ type: 'bookmark', id: bookmark.id }, event.clientX, event.clientY);
        },
      },
      favicon(bookmark.favicon, bookmark.url ? 'globe' : 'folder'),
      h('span', {}, bookmark.title || host(bookmark.url ?? '')),
    );

  const renderBookmarksBar = () => {
    const bar = $('bookmarks-bar');
    const { visible, items } = state.bookmarksBar;
    bar.hidden = !visible;
    if (!visible) return;
    if (!items.length) return bar.replaceChildren(h('span.hint', {}, 'Bấm ngôi sao trên thanh địa chỉ để ghim trang vào đây'));
    const buttons = items.map((item) => Object.assign(createBookmark(item), { bookmarkId: item.id }));
    bar.replaceChildren(...buttons);
    // Phần không vừa chiều ngang được dồn vào menu "»".
    const more = h('button.icon-button.small', { title: 'Các dấu trang còn lại', 'aria-label': 'Các dấu trang còn lại' }, icon('more'));
    const limit = bar.clientWidth - 44;
    const start = buttons.findIndex((button) => button.offsetLeft + button.offsetWidth > limit);
    if (start < 0) return;
    buttons.slice(start).forEach((button) => button.remove());
    more.addEventListener('click', () => openMenu({ type: 'bookmarkOverflow', start }, ...below(more)));
    bar.append(more);
  };
  sortable($('bookmarks-bar'), '.bookmark', {
    onDrop: (element, index) =>
      run('moveBookmark', { id: element.bookmarkId, parent: state.bookmarksBar.items[0].parentId, index }),
  });
  window.addEventListener('resize', renderBookmarksBar);

  const renderInfobar = () => {
    const offer = state.infobar;
    $('infobar').hidden = !offer;
    if (!offer) return;
    const account = offer.username ? `“${offer.username}” ` : '';
    $('infobar').replaceChildren(
      icon('key'),
      h('p', {}, `${offer.isUpdate ? 'Cập nhật' : 'Lưu'} mật khẩu của ${account}cho ${host(offer.origin)}?`),
      h('button.button.primary', { onclick: () => run('saveOfferedLogin') }, offer.isUpdate ? 'Cập nhật' : 'Lưu'),
      h('button.button.plain', { onclick: () => run('neverSaveOfferedLogin') }, 'Không bao giờ'),
      h('button.icon-button', { title: 'Đóng', 'aria-label': 'Đóng', onclick: () => run('dismissOfferedLogin') }, icon('stop')),
    );
  };

  // ---------------------------------------------------------------- Thành phần dùng chung của các trang

  const button = (label, onclick, className = '') => h(`button.button${className}`, { onclick }, label);

  // Thao tác không hoàn tác được phải bấm hai lần.
  const dangerButton = (label, onconfirm, className = '') => {
    let armed;
    const element = button(label, () => {
      if (armed) {
        clearTimeout(armed);
        armed = undefined;
        element.textContent = label;
        return onconfirm();
      }
      element.textContent = 'Bấm lần nữa để xác nhận';
      armed = setTimeout(() => {
        armed = undefined;
        element.textContent = label;
      }, 4000);
    }, `.danger${className}`);
    return element;
  };

  const openLink = (url) => (event) => {
    event.preventDefault();
    const background = event.ctrlKey || event.button === 1;
    if (event.button < 2) run('openUrl', { url, disposition: background ? 'backgroundTab' : 'currentTab' });
  };
  const link = (label, url) => h('button.link', { title: url, onclick: openLink(url), onauxclick: openLink(url) }, label);

  const empty = (message) => h('.empty', {}, message);

  const searchField = (placeholder, onsearch) => {
    let timer;
    return h('input.field.grow', { type: 'search', placeholder, 'aria-label': placeholder,
      oninput: (event) => {
        clearTimeout(timer);
        const { value } = event.target;
        timer = setTimeout(() => onsearch(value.trim()), 120);
      } });
  };

  const pickFile = (accept) =>
    new Promise((resolve) => {
      const input = h('input', { type: 'file', accept });
      input.addEventListener('change', () => resolve(input.files[0]), { once: true });
      input.click();
    });
  const copy = (text) => {
    const area = h('textarea', { value: text });
    document.body.append(area);
    area.select();
    document.execCommand('copy');
    area.remove();
    toast('Đã sao chép');
  };

  const switchRow = (title, details, checked, onchange) =>
    h('label.row.wrap', {},
      h('.main', {}, h('div', {}, title), details && h('small', {}, details)),
      h('input.switch', { type: 'checkbox', role: 'switch', checked, onchange: (event) => onchange(event.target.checked) }));

  // ---------------------------------------------------------------- Các trang nội bộ
  //
  // Mỗi trang là một hàm nhận vùng vẽ và trả về hàm làm mới. `on` liệt kê các phần trạng
  // thái (hoặc `revisions.<tên>`) khiến trang cần làm mới.

  const pages = {};

  pages.newtab = {
    on: ['revisions.history', 'revisions.settings', 'import', 'window'],
    mount: (root) => {
      const body = h('.home');
      root.append(body);
      return async () => {
        const { sites, offerImport } = await request('topSites');
        body.replaceChildren(
          h('h1', {}, 'Ox', h('span', {}, 'i'), 'de'),
          state.window.incognito
            ? h('.offer', {}, h('div', {}, h('h2', {}, 'Bạn đang ở chế độ ẩn danh'),
                h('p', {}, 'Lịch sử, cookie và dữ liệu trang chỉ nằm trong bộ nhớ của cửa sổ này và biến mất khi đóng. Tệp đã tải xuống được giữ lại. Website và nhà mạng vẫn thấy bạn truy cập.')))
            : '',
          offerImport && !state.import.running
            ? h('.offer', {},
                h('.grow', {}, h('h2', {}, 'Mang theo mọi thứ từ Chrome'),
                  h('p', {}, 'Dấu trang, lịch sử, mật khẩu, cookie, tự động điền, công cụ tìm kiếm, thẻ đang mở và tiện ích.')),
                button('Import 1-Click từ Chrome', () => {
                  run('importFromChrome');
                  run('openPage', { page: 'import' });
                }, '.primary'))
            : '',
          h('.sites', {}, sites.map((site) =>
            h('button.site', { title: `${site.title}\n${site.url}`, onclick: openLink(site.url), onauxclick: openLink(site.url) },
              favicon(site.favicon), h('span', {}, site.title || host(site.url))))),
        );
      };
    },
  };

  pages.history = {
    on: ['revisions.history'],
    mount: (root) => {
      let query = '';
      let ticket = 0;
      let count = 0;
      const list = h('div');
      const load = async (beforeMs = null) => {
        const mine = ++ticket;
        const { entries, hasMore } = await request('history', { query, beforeMs });
        if (mine !== ticket) return;
        if (beforeMs === null) {
          list.replaceChildren();
          count = 0;
        }
        list.querySelector('.load-more')?.remove();
        count += entries.length;
        for (const entry of entries) {
          const name = dayName(entry.visitMs);
          if (list.lastElementChild?.dataset.day !== name) {
            const group = h('section', {}, h('h2', {}, name), h('.list'));
            group.dataset.day = name;
            list.append(group);
          }
          list.lastElementChild.lastElementChild.append(
            h('.row', {},
              h('time', {}, clock.format(entry.visitMs)), favicon(entry.favicon),
              h('.main', {}, link(entry.title || entry.url, entry.url), h('small', {}, host(entry.url))),
              h('button.icon-button.small', { title: 'Xóa khỏi lịch sử', 'aria-label': 'Xóa khỏi lịch sử',
                onclick: () => run('deleteVisit', { id: entry.visitId }) }, icon('stop'))));
        }
        if (!count) list.replaceChildren(empty(query ? 'Không tìm thấy trang nào' : 'Chưa có lịch sử duyệt web'));
        if (hasMore) list.append(h('.bar.load-more', {}, button('Xem thêm', () => guarded(load(entries.at(-1).visitMs)))));
      };
      root.append(h('.sheet', {}, h('h1', {}, 'Lịch sử'),
        h('.bar', {}, searchField('Tìm trong lịch sử', (value) => { query = value; guarded(load()); }),
          dangerButton('Xóa toàn bộ lịch sử', () => run('clearHistory'))), list));
      return () => load();
    },
  };

  const DOWNLOAD_STATES = { running: 'Đang tải', paused: 'Đã tạm dừng', completed: '', failed: 'Thất bại', cancelled: 'Đã hủy' };

  pages.downloads = {
    on: ['revisions.downloads'],
    mount: (root) => {
      const list = h('.list');
      const nothing = empty('Chưa tải xuống tệp nào');
      root.append(h('.sheet', {}, h('h1', {}, 'Tệp tải xuống'),
        h('p.lead', {}, 'Tệp lớn được tải bằng nhiều kết nối song song và có thể tạm dừng rồi tải tiếp, kể cả sau khi khởi động lại.'), list, nothing));
      const create = (item) =>
        h('.row', {}, h('.main', {}, h('div'), h('small'), h('.progress', {}, h('i'))), h('.bar'));
      const update = (row, item) => {
        const [name, details, progress] = row.children[0].children;
        const act = (label, type, className = '') => button(label, () => run(type, { id: item.id }), className);
        // Chỉ dựng lại các nút khi trạng thái đổi, để không nuốt cú bấm đang dở.
        if (row.dataset.state !== item.state) {
          row.dataset.state = item.state;
          const file = item.path.split(/[\\/]/).pop();
          name.replaceChildren(item.state === 'completed' ? h('button.link', { title: item.path, onclick: () => run('openDownload', { id: item.id }) }, file) : file);
          row.children[1].replaceChildren(...{
            running: [act('Tạm dừng', 'pauseDownload'), act('Hủy', 'cancelDownload', '.plain')],
            paused: [act('Tải tiếp', 'resumeDownload', '.primary'), act('Hủy', 'cancelDownload', '.plain')],
            completed: [act('Mở thư mục', 'revealDownload'), act('Xóa khỏi danh sách', 'removeDownload', '.plain')],
            failed: [act('Thử lại', 'resumeDownload', '.primary'), act('Xóa khỏi danh sách', 'removeDownload', '.plain')],
            cancelled: [act('Tải lại', 'resumeDownload'), act('Xóa khỏi danh sách', 'removeDownload', '.plain')],
          }[item.state]);
        }
        const amount = item.totalBytes && item.state !== 'completed'
          ? `${bytes(item.receivedBytes)} / ${bytes(item.totalBytes)}` : bytes(item.receivedBytes);
        details.textContent = [DOWNLOAD_STATES[item.state], amount, item.speed && item.state === 'running' ? `${bytes(item.speed)}/s` : '', item.error, host(item.url)]
          .filter(Boolean).join(' · ');
        progress.hidden = !['running', 'paused'].includes(item.state);
        progress.firstChild.style.width = item.totalBytes ? `${(100 * item.receivedBytes) / item.totalBytes}%` : '0';
      };
      return async () => {
        const items = await request('downloads');
        nothing.hidden = items.length > 0;
        list.hidden = !items.length;
        syncList(list, items, (item) => item.id, create, update);
      };
    },
  };

  pages.bookmarks = {
    on: ['revisions.bookmarks'],
    mount: (root) => {
      const open = new Set();
      const list = h('.list');
      let query = '';
      let tree = [];
      let editing = null;

      const folders = (nodes, depth = 0, skip = null) =>
        nodes.filter((node) => node.kind === 'folder' && node.id !== skip)
          .flatMap((node) => [{ id: node.id, label: `${'\u2003'.repeat(depth)}${node.title}` }, ...folders(node.children, depth + 1, skip)]);

      const editor = (node, siblings) => {
        const title = h('input.field.grow', { value: node.title, 'aria-label': 'Tên', placeholder: 'Tên' });
        const url = node.url === null ? null : h('input.field.grow', { value: node.url, 'aria-label': 'Địa chỉ', placeholder: 'Địa chỉ' });
        const parent = h('select.field', { 'aria-label': 'Thư mục' },
          folders(tree, 0, node.id).map((folder) => h('option', { value: folder.id, selected: folder.id === node.parentId }, folder.label)));
        const save = () => {
          editing = null;
          run('updateBookmark', { id: node.id, title: title.value, url: url && url.value });
          if (Number(parent.value) !== node.parentId) run('moveBookmark', { id: node.id, parent: Number(parent.value), index: siblings });
          draw();
        };
        const element = h('.row.wrap', {}, h('.bar.grow', {}, title, url, parent, button('Lưu', save, '.primary'), button('Thôi', () => { editing = null; draw(); }, '.plain')));
        element.addEventListener('keydown', (event) => event.key === 'Enter' && !event.isComposing && save());
        return element;
      };

      const rowsOf = (node, index, siblings, depth) => {
        if (editing === node.id) return [editor(node, siblings)];
        const fixed = depth === 0;
        const folder = node.kind === 'folder';
        const matches = query && !folder;
        if (query && !folder && !`${node.title} ${node.url}`.toLowerCase().includes(query)) return [];
        const children = folder && (open.has(node.id) || query)
          ? node.children.flatMap((child, position) => rowsOf(child, position, node.children.length, depth + 1)) : [];
        if (query && folder && !children.length) return [];
        const toggle = () => {
          if (!open.delete(node.id)) open.add(node.id);
          draw();
        };
        const row = h('.row.indent', {},
          favicon(node.favicon, folder ? 'folder' : 'globe'),
          h('.main', {}, folder
            ? h('button.link', { onclick: toggle, 'aria-expanded': String(open.has(node.id)) }, `${open.has(node.id) ? '▾' : '▸'} ${node.title} (${node.children.length})`)
            : link(node.title || node.url, node.url), matches ? h('small', {}, node.url) : ''),
          !fixed && !query && index > 0 && h('button.icon-button.small', { title: 'Đưa lên', 'aria-label': 'Đưa lên', onclick: () => run('moveBookmark', { id: node.id, parent: node.parentId, index: index - 1 }) }, '↑'),
          !fixed && !query && index < siblings - 1 && h('button.icon-button.small', { title: 'Đưa xuống', 'aria-label': 'Đưa xuống', onclick: () => run('moveBookmark', { id: node.id, parent: node.parentId, index: index + 1 }) }, '↓'),
          folder && button('Thư mục mới', () => { open.add(node.id); run('addBookmarkFolder', { parent: node.id, title: 'Thư mục mới' }); }, '.plain'),
          !fixed && button('Sửa', () => { editing = node.id; draw(); }, '.plain'),
          !fixed && dangerButton('Xóa', () => run('removeBookmark', { id: node.id }), '.plain'));
        row.style.setProperty('--depth', depth);
        return [row, ...children];
      };
      const draw = () => {
        const rows = tree.flatMap((node, index) => rowsOf(node, index, tree.length, 0));
        list.replaceChildren(...(rows.length ? rows : [empty('Không tìm thấy dấu trang nào')]));
      };
      root.append(h('.sheet', {}, h('h1', {}, 'Dấu trang'),
        h('.bar', {}, searchField('Tìm dấu trang', (value) => { query = value.toLowerCase(); draw(); })), list));
      return async () => {
        tree = await request('bookmarks');
        if (!open.size && tree.length) open.add(tree[0].id);
        draw();
      };
    },
  };

  const importPasswords = async () => {
    const file = await pickFile('.csv,text/csv');
    if (file) run('importPasswordsCsv', { text: await file.text() });
  };
  const importCookies = async () => {
    const file = await pickFile('.json,.txt,application/json,text/plain');
    if (file) run('importCookies', { text: await file.text() });
  };

  pages.passwords = {
    on: ['revisions.logins', 'revisions.addresses'],
    mount: (root) => {
      let query = '';
      let ticket = 0;
      const logins = h('.list');
      const addresses = h('.list');
      const entries = h('p.muted');
      const warning = h('p.lead', {});
      const loginRow = (login) => {
        const secret = h('span.secret', {}, '••••••••');
        let shown = false;
        const show = button('Hiện', async () => {
          shown = !shown;
          secret.textContent = shown ? await request('revealLogin', { id: login.id }) : '••••••••';
          show.textContent = shown ? 'Ẩn' : 'Hiện';
        }, '.plain');
        return h('.row', {},
          h('.main', {}, link(host(login.origin), login.origin), h('small', {}, login.username || '(không có tên)')), secret, show,
          button('Sao chép', () => guarded(request('revealLogin', { id: login.id }).then(copy)), '.plain'),
          dangerButton('Xóa', () => run('removeLogin', { id: login.id }), '.plain'));
      };
      const refresh = async () => {
        const mine = ++ticket;
        const [saved, autofill] = await Promise.all([request('logins', { query }), request('addresses')]);
        if (mine !== ticket) return;
        warning.textContent = saved.osProtected
          ? 'Mật khẩu được mã hóa AES-256-GCM; khóa nằm trong kho bảo mật của hệ điều hành.'
          : 'Mật khẩu được mã hóa AES-256-GCM. Hệ điều hành không có kho bảo mật nên khóa nằm trong một tệp chỉ bạn đọc được; hãy bật mã hóa ổ đĩa để an toàn hơn.';
        logins.replaceChildren(...(saved.logins.length ? saved.logins.map(loginRow) : [empty(query ? 'Không tìm thấy tài khoản nào' : 'Chưa lưu mật khẩu nào')]));
        addresses.replaceChildren(...(autofill.profiles.length
          ? autofill.profiles.map((profile) => h('.row', {},
              h('.main', {}, h('div', {}, profile.fields.name || profile.fields.email || 'Địa chỉ'),
                h('small', {}, Object.entries(profile.fields).filter(([key]) => key !== 'name').map(([, value]) => value).join(' · '))),
              dangerButton('Xóa', () => run('removeAddress', { guid: profile.guid }), '.plain')))
          : [empty('Chưa có địa chỉ nào')]));
        entries.textContent = `${autofill.entryCount} giá trị biểu mẫu khác đã được nhập từ Chrome.`;
      };
      root.append(h('.sheet', {}, h('h1', {}, 'Mật khẩu và tự động điền'), warning,
        h('.bar', {}, searchField('Tìm theo website hoặc tên tài khoản', (value) => { query = value; guarded(refresh()); }),
          button('Nhập từ tệp CSV…', () => guarded(importPasswords()))),
        logins, h('h2', {}, 'Địa chỉ'), addresses,
        h('.bar', {}, entries, dangerButton('Xóa dữ liệu tự động điền', () => run('clearAutofill')))));
      return refresh;
    },
  };

  pages.settings = {
    on: ['revisions.settings', 'window'],
    mount: (root) => {
      const body = h('.sheet');
      root.append(body);
      return async () => {
        const { settings, searchEngines, downloadDirectory, dataDirectory, engine, version } = await request('settings');
        const save = (changes) => run('saveSettings', { settings: { ...settings, ...changes } });
        const text = (value, onchange) => h('input.field.grow', { value, onchange: (event) => onchange(event.target.value.trim()) });
        const section = (title, ...rows) => [h('h2', {}, title), h('.list', {}, rows)];
        const row = (title, details, ...controls) => h('.row.wrap', {}, h('.main', {}, h('div', {}, title), details && h('small', {}, details)), controls);
        body.replaceChildren(h('h1', {}, 'Cài đặt'),
          ...section('Khởi động và tìm kiếm',
            switchRow('Mở lại các thẻ của lần trước', 'Chỉ thẻ đang xem được tải; các thẻ khác ngủ cho tới khi bạn mở.', settings.restoreSession, (restoreSession) => save({ restoreSession })),
            switchRow('Hiện thanh dấu trang', '', settings.showBookmarksBar, (showBookmarksBar) => save({ showBookmarksBar })),
            row('Công cụ tìm kiếm mặc định', 'Gõ từ khóa rồi dấu cách để tìm bằng công cụ khác.',
              h('select.field', { 'aria-label': 'Công cụ tìm kiếm', onchange: (event) => save({ searchEngine: event.target.value }) },
                searchEngines.map((item) => h('option', { value: item.keyword, selected: item.keyword === settings.searchEngine }, `${item.name} (${item.keyword})`))))),
          ...section('Bộ nhớ',
            switchRow('Cho thẻ không dùng ngủ đông', 'Đóng tiến trình của thẻ nền để trả lại RAM. Thẻ đang phát nhạc, đang nhập dở biểu mẫu hoặc được ghim thì được giữ lại.', settings.suspendTabs, (suspendTabs) => save({ suspendTabs })),
            row('Ngủ sau bao nhiêu phút', '', h('input.field.number', { type: 'number', min: 1, max: 1440, value: settings.suspendAfterMinutes, disabled: !settings.suspendTabs, 'aria-label': 'Số phút',
              onchange: (event) => save({ suspendAfterMinutes: Math.round(Number(event.target.value)) || settings.suspendAfterMinutes }) }))),
          ...section('Quyền riêng tư',
            switchRow('Chặn quảng cáo và trình theo dõi', 'Dùng danh sách EasyList và EasyPrivacy, chặn trước khi yêu cầu rời khỏi máy.', settings.blockAds, (blockAds) => save({ blockAds })),
            row('Danh sách bộ lọc', 'Tự cập nhật định kỳ khi khởi động.', button('Cập nhật ngay', () => run('updateFilterLists'))),
            ...settings.adBlockExceptions.map((site) => row(site, 'Được phép hiện quảng cáo',
              button('Bỏ', () => save({ adBlockExceptions: settings.adBlockExceptions.filter((other) => other !== site) }), '.plain'))),
            switchRow('Hỏi lưu mật khẩu', '', settings.offerToSavePasswords, (offerToSavePasswords) => save({ offerToSavePasswords }))),
          ...section('Tệp tải xuống',
            row('Thư mục lưu', 'Để trống để dùng thư mục mặc định.', text(downloadDirectory, (value) => save({ downloadDirectory: value || null })))),
          ...section('Giới thiệu',
            row(`Oxide ${version}`, `Nhân hiển thị: ${engine} · Dữ liệu: ${dataDirectory}`),
            row('Chuyển dữ liệu từ Chrome', '', button('Mở', () => run('openPage', { page: 'import' })))),
          state.window.incognito ? h('p.muted', {}, 'Thay đổi trong cửa sổ ẩn danh không được lưu lại.') : '');
      };
    },
  };

  const SUPPORT = { full: ['Chạy đầy đủ', '.good'], partial: ['Chạy một phần', ''], unsupported: ['Không chạy được', '.bad'] };

  pages.extensions = {
    on: ['revisions.extensions', 'window'],
    mount: (root) => {
      const list = h('.list');
      const lead = h('p.lead');
      const install = async () => {
        const file = await pickFile('.crx');
        if (!file) return;
        const reader = new FileReader();
        reader.addEventListener('load', () => run('installExtension', { data: reader.result.split(',')[1] ?? '' }));
        reader.readAsDataURL(file);
      };
      const actions = h('.bar', {}, button('Cài từ tệp .crx…', () => guarded(install())));
      root.append(h('.sheet', {}, h('h1', {}, 'Tiện ích'), lead, actions, list));
      return async () => {
        const { extensions, native, engine } = await request('extensions');
        actions.hidden = list.hidden = state.window.incognito;
        if (state.window.incognito) {
          lead.textContent = 'Hãy dùng cửa sổ thường để cài và quản lý tiện ích.';
          return;
        }
        lead.textContent = native
          ? `Tiện ích Chrome chạy trực tiếp trong ${engine === 'cef' ? 'Chromium (CEF)' : 'WebView2'}. Thay đổi có hiệu lực sau khi khởi động lại.`
          : 'Trên hệ điều hành này, cầu nối tiện ích chạy content script và chrome.storage. Tiện ích cần trang nền, popup hoặc chặn mạng chỉ chạy một phần.';
        list.replaceChildren(...(extensions.length
          ? extensions.map((extension) => {
              const [label, tone] = SUPPORT[extension.support];
              return h('.row.wrap', {},
                h('.main', {}, h('div', {}, `${extension.name} `, h('span.muted', {}, extension.version)), h('small', {}, extension.description),
                  extension.limitations.length ? h('ul.notes', {}, extension.limitations.map((note) => h('li', {}, note))) : ''),
                h(`span.badge${tone}`, {}, label),
                dangerButton('Gỡ', () => run('removeExtension', { id: extension.id }), '.plain'),
                h('input.switch', { type: 'checkbox', role: 'switch', 'aria-label': `Bật ${extension.name}`, checked: extension.enabled, disabled: extension.support === 'unsupported',
                  onchange: (event) => run('setExtensionEnabled', { id: extension.id, enabled: event.target.checked }) }));
            })
          : [empty('Chưa có tiện ích nào')]));
      };
    },
  };

  pages.memory = {
    on: ['tabs', 'icons', 'memory'],
    mount: (root) => {
      const stats = h('.stats');
      const list = h('.list');
      root.append(h('.sheet', {}, h('h1', {}, 'Bộ nhớ'),
        h('p.lead', {}, 'Số đo lấy từ hệ điều hành mỗi 10 giây. Thẻ cùng website có thể dùng chung một tiến trình, khi đó RAM được chia đều.'),
        stats, h('.bar', {}, button('Cho mọi thẻ nền ngủ đông', () => run('suspendBackgroundTabs'), '.primary')), list));
      const create = (tab) => h('.row', {}, h('span'), h('.main', {}, link(tab.title, tab.url), h('small')), h('span.number'),
        button('Cho ngủ đông', () => run('suspendTab', { tab: tab.id })), button('Mở', () => run('activateTab', { tab: tab.id }), '.plain'));
      const update = (row, tab) => {
        const [image, main, amount, sleep] = row.children;
        image.replaceChildren(favicon(state.icons[tab.id], tab.url.startsWith('oxide:') ? 'app' : 'globe'));
        main.children[0].textContent = tab.title;
        const internal = tab.url.startsWith('oxide:');
        main.children[1].textContent = internal ? 'Trang nội bộ, không cần tiến trình riêng' : tab.asleep ? 'Đang ngủ đông' : 'Đang chạy';
        amount.textContent = tab.asleep
          ? (tab.saved ? `tiết kiệm ${bytes(tab.saved)}` : tab.suspended ? 'đang ngủ đông' : 'chưa tải')
          : internal ? '' : bytes(tab.memory);
        amount.classList.toggle('saved', tab.asleep);
        sleep.hidden = tab.asleep || internal || tab.id === state.tabs.active;
      };
      return () => {
        const { total, saved, asleep } = state.memory;
        const stat = (value, label) => h('.stat', {}, h('b', {}, value), h('span.muted', {}, label));
        stats.replaceChildren(stat(total ? bytes(total) : '…', 'toàn bộ trình duyệt đang dùng'), stat(bytes(saved), 'đã trả lại nhờ ngủ đông'), stat(`${asleep} / ${state.tabs.items.length}`, 'thẻ không chiếm RAM'));
        syncList(list, state.tabs.items, (tab) => tab.id, create, update);
      };
    },
  };

  const CATEGORIES = {
    bookmarks: 'Dấu trang', history: 'Lịch sử', passwords: 'Mật khẩu', cookies: 'Cookie', autofill: 'Tự động điền',
    searchEngines: 'Công cụ tìm kiếm', tabs: 'Thẻ đang mở', extensions: 'Tiện ích',
  };

  pages.import = {
    on: ['import', 'window'],
    mount: (root) => {
      const source = h('div');
      const progress = h('div');
      let profiles = null;
      const chosen = new Set(Object.keys(CATEGORIES));
      let path = null;
      const start = () => run('importFromChrome', { profile: path, categories: [...chosen] });
      root.append(h('.sheet', {}, h('h1', {}, 'Chuyển từ Chrome'),
        h('p.lead', {}, 'Dữ liệu được sao chép rồi đọc từ bản sao, nên Chrome không bị thay đổi và có thể vẫn đang mở; trên Windows, một số mục cần đóng Chrome hoàn toàn.'), source, progress,
        h('h2', {}, 'Nhập từ tệp'),
        h('.list', {},
          h('.row.wrap', {}, h('.main', {}, h('div', {}, 'Mật khẩu (CSV)'),
            h('small', {}, 'Trong Chrome: Trình quản lý mật khẩu → Cài đặt → Xuất mật khẩu. Hãy xóa tệp CSV sau khi nhập vì nó không được mã hóa.')), button('Chọn tệp…', () => guarded(importPasswords()))),
          h('.row.wrap', {}, h('.main', {}, h('div', {}, 'Cookie (JSON hoặc Netscape)'),
            h('small', {}, 'Tệp do một tiện ích xuất cookie trong Chrome tạo ra, dạng JSON hoặc cookies.txt.')), button('Chọn tệp…', () => guarded(importCookies()))))));
      const drawSource = () => {
        if (state.window.incognito) return source.replaceChildren(empty('Hãy dùng cửa sổ thường để chuyển dữ liệu.'));
        if (!profiles.length) return source.replaceChildren(empty('Không tìm thấy hồ sơ Chrome nào trên máy này.'));
        path ??= profiles[0].path;
        source.replaceChildren(
          h('.list', {}, profiles.map((profile) => h('label.row', {},
            h('input', { type: 'radio', name: 'profile', checked: profile.path === path, onchange: () => { path = profile.path; } }),
            h('.main', {}, h('div', {}, profile.name), h('small', {}, profile.email || profile.directory)),
            profile.isLastUsed && h('span.badge', {}, 'Dùng gần nhất')))),
          h('.checks', {}, Object.entries(CATEGORIES).map(([key, label]) => h('label', {},
            h('input', { type: 'checkbox', checked: chosen.has(key), onchange: (event) => { if (event.target.checked) chosen.add(key); else chosen.delete(key); } }), label))),
          h('.bar', {}, h('button.button.primary', { onclick: start, disabled: state.import.running }, 'Import 1-Click từ Chrome')));
      };
      const drawProgress = () => {
        const { running, current, report } = state.import;
        if (running) return progress.replaceChildren(h('.bar', { role: 'status' }, h('.spinner'), h('span', {}, `Đang chuyển ${(CATEGORIES[current] ?? 'dữ liệu').toLowerCase()}…`)));
        if (!report) return progress.replaceChildren();
        progress.replaceChildren(h('h2', {}, `Đã chuyển từ “${report.profileName}”`),
          h('.list', {}, report.categories.map((item) => h('.row.wrap', {},
            h('.main', {}, h('div', {}, CATEGORIES[item.category]), item.message && h('small', {}, item.message)),
            item.needsFileImport && h('span.badge', {}, 'Cần nhập từ tệp'),
            item.failed > 0 && h('span.badge.bad', {}, `${item.failed} lỗi`),
            h('span.number', {}, item.imported.toLocaleString('vi-VN'))))));
      };
      return async () => {
        profiles ??= state.window.incognito ? [] : await request('chromeProfiles');
        drawSource();
        drawProgress();
      };
    },
  };

  // ---------------------------------------------------------------- Vùng nội dung

  let mounted = { key: null, page: null, refresh: () => {} };
  const refreshPage = () => guarded(Promise.resolve(mounted.refresh()));

  const renderPage = (changed) => {
    const page = state.page;
    const key = page?.crashed ? 'crashed' : page?.internal ?? null;
    if (mounted.key !== key) {
      const root = $('page');
      root.replaceChildren();
      root.scrollTop = 0;
      mounted = { key, page: pages[key] ?? null, refresh: () => {} };
      if (key === 'crashed') {
        root.append(h('.crash', {}, icon('sad'), h('h1', {}, 'Trang đã gặp sự cố'),
          h('p.muted', {}, 'Tiến trình hiển thị của trang này đã dừng đột ngột.'), button('Tải lại', () => run('reload'), '.primary')));
      } else if (mounted.page) {
        mounted.refresh = mounted.page.mount(root);
        refreshPage();
      }
    } else if (mounted.page?.on.some((name) => changed.has(name))) {
      refreshPage();
    }
  };

  const apply = (changes) => {
    const changed = new Set(Object.keys(changes));
    for (const [name, revision] of Object.entries(changes.revisions ?? {})) {
      if (state.revisions[name] !== revision) changed.add(`revisions.${name}`);
    }
    Object.assign(state, changes);
    if (changed.has('window')) {
      document.documentElement.classList.toggle('incognito', state.window.incognito);
      $('incognito-badge').hidden = !state.window.incognito;
    }
    if (changed.has('tabs') || changed.has('icons')) renderTabs();
    if (changed.has('page') || changed.has('tabs')) renderToolbar();
    if (changed.has('memory')) renderMemoryChip();
    if (changed.has('downloads')) renderDownloadsButton();
    if (changed.has('bookmarksBar')) renderBookmarksBar();
    if (changed.has('infobar')) renderInfobar();
    renderPage(changed);
  };

  // Giao diện không phải một trang web: không có menu "Tải lại", và thả tệp vào đây không
  // được thay thế nó.
  window.addEventListener('contextmenu', (event) => {
    if (!event.target.closest('input, textarea, .secret')) event.preventDefault();
  });
  for (const type of ['dragover', 'drop']) window.addEventListener(type, (event) => event.preventDefault());

  window.oxide = {
    apply,
    toast,
    resolve: (id, value) => settle(id, 'resolve', value),
    reject: (id, message) => settle(id, 'reject', message),
    focusOmnibox: () => {
      address.focus();
      address.select();
    },
  };
  renderMemoryChip();
  renderDownloadsButton();
  send({ type: 'ready' });
})();
