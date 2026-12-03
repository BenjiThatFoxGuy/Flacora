const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');

function appWith(response) {
  let requests = 0;
  const alert = { textContent: '', hidden: true };
  const main = { querySelectorAll: () => [] };
  const document = {
    getElementById: (id) => ({ main, tabs: { addEventListener() {} }, toasts: {}, 'enqueue-error': alert })[id] ?? null,
  };
  const context = vm.createContext({ document, URL, fetch: async () => { requests++; return response; } });
  const source = fs.readFileSync(path.join(__dirname, 'app.js'), 'utf8');
  vm.runInContext(source.slice(0, source.lastIndexOf('\nrefresh();')), context);
  vm.runInContext("state = { installed: [], catalog: {} }; ui.urls = 'bad link';", context);
  return { context, alert, requests: () => requests };
}

test('invalid enqueue shows an inline error and keeps the draft', async () => {
  const { context, alert, requests } = appWith({ ok: true, status: 204 });
  await assert.doesNotReject(vm.runInContext('enqueue()', context));
  assert.equal(requests(), 0);
  assert.equal(vm.runInContext('ui.urls', context), 'bad link');
  assert.equal(alert.textContent, 'Use complete track URLs');
  assert.equal(alert.hidden, false);
});

test('server rejection is shown without losing a valid link', async () => {
  const { context, alert, requests } = appWith({ ok: false, text: async () => 'No downloader available' });
  vm.runInContext("ui.urls = 'https://example.test/track/1';", context);
  await assert.doesNotReject(vm.runInContext('enqueue()', context));
  assert.equal(requests(), 1);
  assert.equal(vm.runInContext('ui.urls', context), 'https://example.test/track/1');
  assert.equal(alert.textContent, 'No downloader available');
  assert.equal(alert.hidden, false);
});

test('accepted link clears only the submitted draft', async () => {
  const { context, requests } = appWith({ ok: true, status: 204 });
  vm.runInContext("ui.urls = 'https://example.test/track/1'; ui.enqueueError = 'old error'; refresh = async () => {};", context);
  await vm.runInContext('enqueue()', context);
  assert.equal(requests(), 1);
  assert.equal(vm.runInContext('ui.urls', context), '');
  assert.equal(vm.runInContext('ui.enqueueError', context), '');
});
