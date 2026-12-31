// The only script in the sandboxed email iframe (ammonia strips the rest).
// Keep it an EXTERNAL file (gotcha #29): the srcdoc frame inherits CSP `script-src 'self'`, which
// silently blocks
// inline scripts and clips emails to 200px. WebKit ignores 'sha256-...' hashes here.
(function () {
  function reportHeight() {
    var h = Math.max(
      document.body ? document.body.scrollHeight : 0,
      document.body ? document.body.offsetHeight : 0,
      document.documentElement ? document.documentElement.scrollHeight : 0,
      document.documentElement ? document.documentElement.offsetHeight : 0,
      200
    );
    parent.postMessage({ type: 'cxmail-frame-height', height: h }, '*');
  }

  // Report height on load, after images settle, and on DOM mutations
  reportHeight();
  setTimeout(reportHeight, 50);
  setTimeout(reportHeight, 300);
  if (window.MutationObserver && document.body) {
    new MutationObserver(reportHeight).observe(document.body, {
      childList: true, subtree: true, characterData: true, attributes: true
    });
  }

  // Right-click on an <img>: suppress WKWebView's broken native menu (its
  // Save/Copy/Open items need a WKUIDelegate Tauri doesn't wire) and ask the
  // parent to render a CXMail-styled menu. Non-image right-clicks fall through
  // so native text-selection menus (Copy, etc.) keep working.
  document.addEventListener('contextmenu', function (e) {
    var target = e.target;
    var img = target && target.closest ? target.closest('img') : null;
    if (!img) return;
    var src = img.currentSrc || img.getAttribute('src') || '';
    if (!src) return; // defense: blocked remote images have empty src
    e.preventDefault();
    parent.postMessage({
      type: 'cxmail-image-contextmenu',
      src: src,
      clientX: e.clientX,
      clientY: e.clientY,
    }, '*');
  });

  // Tell the parent to dismiss its image menu when the user clicks or scrolls
  // inside the iframe — the parent's outside-pointerdown listener never sees
  // events that originate inside the iframe.
  document.addEventListener('pointerdown', function () {
    parent.postMessage({ type: 'cxmail-iframe-pointerdown' }, '*');
  }, true);
  document.addEventListener('wheel', function () {
    parent.postMessage({ type: 'cxmail-iframe-wheel' }, '*');
  }, { passive: true });

  // Selection is opaque to the parent: relay bounded text and frame-local
  // coordinates. Leave contextmenu untouched so native text Copy still works.
  var selecting = false;
  function reportSelection() {
    var selection = window.getSelection();
    var text = selection && !selection.isCollapsed ? selection.toString().slice(0, 4000) : '';
    var rect = text && selection.rangeCount ? selection.getRangeAt(0).getBoundingClientRect() : null;
    parent.postMessage({
      type: 'cxmail-selection',
      text: text,
      rect: rect ? { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom } : null,
    }, '*');
  }
  document.addEventListener('pointerdown', function (e) {
    if (e.button === 0) selecting = true;
  });
  document.addEventListener('pointerup', function (e) {
    selecting = false;
    if (e.button === 0) reportSelection();
  });
  document.addEventListener('pointercancel', function () { selecting = false; });
  document.addEventListener('keyup', function (e) {
    if (e.key !== 'Escape') reportSelection();
  });
  document.addEventListener('selectionchange', function () {
    if (!selecting) reportSelection();
  });
  document.addEventListener('keydown', function (e) {
    if (e.key === 'Escape') parent.postMessage({ type: 'cxmail-iframe-escape' }, '*');
  });

  // Intercept link clicks and relay to parent via postMessage
  document.addEventListener('click', function (e) {
    var target = e.target;
    var anchor = target.closest ? target.closest('a') : null;
    // If click was on a wrapper (td, div) that contains a single link, use it
    if (!anchor && target.querySelector) {
      anchor = target.querySelector('a');
    }
    if (!anchor) return;
    var href = anchor.getAttribute('href');
    if (!href) return;
    if (href.indexOf('http://') === 0 || href.indexOf('https://') === 0 || href.indexOf('mailto:') === 0) {
      e.preventDefault();
      e.stopPropagation();
      parent.postMessage({ type: 'cxmail-open-link', href: href }, '*');
    }
  });

  // Restore remote images on permission. The frame's origin is null, so filter on `event.source`;
  // ammonia already allowlisted the src (http/https).
  window.addEventListener('message', function (e) {
    if (e.source !== window.parent) return;
    var data = e.data;
    if (!data || data.type !== 'cxmail-load-images') return;
    var imgs = document.querySelectorAll('img[data-original-src]');
    for (var i = 0; i < imgs.length; i++) {
      var img = imgs[i];
      var orig = img.getAttribute('data-original-src');
      if (orig) {
        img.setAttribute('src', orig);
        img.removeAttribute('data-original-src');
      }
    }
    reportHeight();
  });
})();
