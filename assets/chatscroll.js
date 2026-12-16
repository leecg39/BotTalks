window.setupChatScroll = ({ area, logs, track, latest, language }) => {
  const thumb = track.querySelector('.chat-scroll-thumb');
  const english = language === 'en';
  const latestLabel = english ? 'Jump to latest message' : '맨 아래로 이동';
  track.setAttribute('aria-label', english ? 'Chat scroll position' : '대화 스크롤 위치');
  latest.setAttribute('aria-label', latestLabel);
  latest.title = latestLabel;
  area.dataset.scrollEnhanced = '';

  let frame = 0;
  let drag = null;
  const activeLog = () => logs.find(log => !log.hidden);
  const scrollRange = log => Math.max(0, log.scrollHeight - log.clientHeight);

  function geometry(log) {
    const height = track.clientHeight;
    const size = Math.min(height, Math.max(28, height * log.clientHeight / log.scrollHeight));
    return { size, travel: height - size };
  }

  function update() {
    frame = 0;
    const log = activeLog();
    const range = log ? scrollRange(log) : 0;
    const scrollable = log && log.clientHeight > 0 && range > 1;
    track.hidden = !scrollable;
    latest.hidden = !scrollable || range - log.scrollTop <= 24;
    if (!scrollable) return;

    const { size, travel } = geometry(log);
    const position = Math.min(range, Math.max(0, log.scrollTop));
    thumb.style.height = `${size}px`;
    thumb.style.transform = `translateY(${travel * position / range}px)`;
    track.setAttribute('aria-controls', log.id);
    track.setAttribute('aria-valuemin', '0');
    track.setAttribute('aria-valuemax', String(range));
    track.setAttribute('aria-valuenow', String(Math.round(position)));
  }

  function requestUpdate() {
    if (!frame) frame = requestAnimationFrame(update);
  }

  const sizeObserver = new ResizeObserver(requestUpdate);
  function observeSizes() {
    sizeObserver.disconnect();
    sizeObserver.observe(area);
    for (const log of logs) {
      sizeObserver.observe(log);
      if (log.firstElementChild) sizeObserver.observe(log.firstElementChild);
    }
  }
  const logObserver = new MutationObserver(records => {
    if (records.some(record => record.type === 'childList')) observeSizes();
    requestUpdate();
  });
  for (const log of logs) {
    log.addEventListener('scroll', requestUpdate, { passive: true });
    logObserver.observe(log, { childList: true, attributes: true, attributeFilter: ['hidden'] });
  }
  observeSizes();
  requestUpdate();

  function moveThumb(event) {
    if (!drag || drag.id !== event.pointerId || drag.log !== activeLog()) return;
    const { travel } = geometry(drag.log);
    if (travel <= 0) return;
    const position = event.clientY - track.getBoundingClientRect().top - drag.offset;
    drag.log.scrollTop = position / travel * scrollRange(drag.log);
  }

  track.addEventListener('pointerdown', event => {
    const log = activeLog();
    if (!log || !event.isPrimary || event.button !== 0 || !scrollRange(log)) return;
    const bounds = thumb.getBoundingClientRect();
    const offset = event.clientY >= bounds.top && event.clientY <= bounds.bottom
      ? event.clientY - bounds.top
      : bounds.height / 2;
    drag = { id: event.pointerId, log, offset };
    track.setPointerCapture(event.pointerId);
    if (document.activeElement === track) track.blur();
    event.preventDefault();
    moveThumb(event);
  });
  track.addEventListener('pointermove', moveThumb);
  track.addEventListener('lostpointercapture', event => {
    if (drag?.id === event.pointerId) drag = null;
  });

  track.addEventListener('keydown', event => {
    const log = activeLog();
    if (!log) return;
    const positions = {
      ArrowUp: log.scrollTop - 40,
      ArrowDown: log.scrollTop + 40,
      PageUp: log.scrollTop - log.clientHeight,
      PageDown: log.scrollTop + log.clientHeight,
      Home: 0,
      End: scrollRange(log),
    };
    if (!Object.hasOwn(positions, event.key)) return;
    event.preventDefault();
    log.scrollTop = positions[event.key];
  });

  latest.addEventListener('click', () => {
    const log = activeLog();
    if (!log) return;
    log.scrollTop = scrollRange(log);
    if (document.activeElement === latest) log.focus({ preventScroll: true });
    requestUpdate();
  });
};
