// Unit tests for signing in to a profile without a password. Run with:
//
//     node --test src/web/passwordless-login.test.js
//
// (or `just test-js`). The page's own click handler mirrors jellyfin-web 12.
const test = require('node:test');
const assert = require('node:assert');

const flush = () => new Promise(resolve => setImmediate(resolve));

function setup({ version = '12.4.0', stored = {}, passwordlessSignIn = true } = {}) {
    const listeners = {};
    const log = [];
    const requests = [];
    const storage = { ...stored };
    console.debug = console.warn = () => {};
    global.window = {
        jmpInfo: { settings: { main: { passwordlessSignIn } } },
        addEventListener: (name, fn) => { listeners[name] = fn; },
        localStorage: {
            getItem: key => storage[key] ?? null,
            setItem: (key, value) => { storage[key] = value; }
        },
        ApiClient: {
            serverId: () => 's1',
            serverVersion: () => version,
            getUrl: path => path,
            ajax: request => new Promise((resolve, reject) => {
                requests.push({ ...JSON.parse(request.data), accept: () => resolve({}), refuse: status => reject({ status }) });
            })
        }
    };
    delete require.cache[require.resolve('./passwordless-login.js')];
    require('./passwordless-login.js');

    const click = (target, pageHandler) => {
        let stopped = false;
        listeners.click?.({ target, preventDefault() {}, stopImmediatePropagation() { stopped = true; } });
        if (!stopped) pageHandler();
    };
    const card = (name, haspw = 'true') => {
        const attributes = { 'data-username': name, 'data-haspw': haspw };
        const content = {
            getAttribute: key => attributes[key],
            setAttribute: (key, value) => { attributes[key] = value; }
        };
        const self = {
            isConnected: true,
            closest: () => self,
            querySelector: () => content,
            click: () => click(self, () => log.push((attributes['data-haspw'] === 'false' ? 'sign in ' : 'form ') + name))
        };
        return self;
    };
    const submit = (name, password) => {
        const fields = { '#txtManualName': { value: name }, '#txtManualPassword': { value: password } };
        const form = { closest: () => form, querySelector: key => fields[key] };
        listeners.submit({ target: form });
    };
    const clickElsewhere = () => click({ closest: () => null }, () => log.push('elsewhere'));
    return { log, requests, storage, card, submit, clickElsewhere };
}

test('a profile without a password signs in on one click', async () => {
    const t = setup();
    t.card('Ann').click();
    assert.deepStrictEqual(t.log, []);
    assert.strictEqual(t.requests[0].Username, 'Ann');
    assert.strictEqual(t.requests[0].Pw, '');
    t.requests[0].accept();
    await flush();
    assert.deepStrictEqual(t.log, ['sign in Ann']);
});

test('a profile with a password shows the form, and is asked only once', async () => {
    const t = setup();
    t.card('Bob').click();
    t.requests[0].refuse(401);
    await flush();
    assert.deepStrictEqual(t.log, ['form Bob']);
    t.card('Bob').click();
    assert.deepStrictEqual(t.log, ['form Bob', 'form Bob']);
    assert.strictEqual(t.requests.length, 1);

    const later = setup({ stored: t.storage });
    later.card('Bob').click();
    assert.deepStrictEqual(later.log, ['form Bob']);
    assert.strictEqual(later.requests.length, 0);
});

test('a failure other than a refusal shows the form and is not remembered', async () => {
    const t = setup();
    t.card('Bob').click();
    t.requests[0].refuse(503);
    await flush();
    assert.deepStrictEqual(t.log, ['form Bob']);
    t.card('Bob').click();
    assert.strictEqual(t.requests.length, 2);
});

test('submitting the form without a password has the profile asked again', async () => {
    const t = setup();
    t.card('Bob').click();
    t.requests[0].refuse(401);
    await flush();
    t.submit('bob', 'secret');
    t.card('Bob').click();
    assert.strictEqual(t.requests.length, 1);
    t.submit('bob', '');
    t.card('Bob').click();
    assert.strictEqual(t.requests.length, 2);
});

test('a double click asks once', async () => {
    const t = setup();
    const ann = t.card('Ann');
    ann.click();
    ann.click();
    assert.strictEqual(t.requests.length, 1);
    t.requests[0].accept();
    await flush();
    assert.deepStrictEqual(t.log, ['sign in Ann']);
});

test('a later choice wins over an answer still on its way', async () => {
    const t = setup();
    t.card('Ann').click();
    t.card('Bob').click();
    t.requests[0].accept();
    t.requests[1].refuse(401);
    await flush();
    assert.deepStrictEqual(t.log, ['form Bob']);
    t.card('Ann').click();
    t.clickElsewhere();
    t.requests[2].accept();
    await flush();
    assert.deepStrictEqual(t.log, ['form Bob', 'elsewhere']);
});

test('nothing is asked where the server tells which profiles have a password', () => {
    const old = setup({ version: '10.11.8' });
    old.card('Bob').click();
    old.card('Ann', 'false').click();
    assert.deepStrictEqual(old.log, ['form Bob', 'sign in Ann']);
    assert.strictEqual(old.requests.length, 0);
});

test('turned off, a click is left to jellyfin-web', () => {
    const t = setup({ passwordlessSignIn: false });
    t.card('Bob').click();
    assert.deepStrictEqual(t.log, ['form Bob']);
    assert.strictEqual(t.requests.length, 0);
});
