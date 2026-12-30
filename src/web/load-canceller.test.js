// Unit tests for cancelling a video that is still loading. Run with:
//
//     node --test src/web/load-canceller.test.js
//
// (or `just test-js`). The playbackManager below mirrors the play chain of
// jellyfin-web 10.11 step by step, with each server request held open until
// the test answers it. The player and the canceller are the real ones.
const test = require('node:test');
const assert = require('node:assert');

const Events = {
    on(obj, name, fn) {
        obj._callbacks = obj._callbacks || {};
        (obj._callbacks[name] = obj._callbacks[name] || []).push(fn);
    },
    off(obj, name, fn) {
        const list = obj._callbacks?.[name] || [];
        const i = list.indexOf(fn);
        if (i !== -1) list.splice(i, 1);
    },
    trigger(obj, name, args = []) {
        for (const fn of [...(obj._callbacks?.[name] || [])]) fn.apply(obj, [{ type: name }, ...args]);
    }
};

const flush = () => new Promise(resolve => setImmediate(resolve));

function target() {
    const listeners = {};
    return {
        addEventListener(name, fn) { (listeners[name] = listeners[name] || []).push(fn); },
        fire(name, props = {}) {
            const e = {
                button: 0, detail: 1, stopped: false,
                preventDefault() {}, stopImmediatePropagation() { this.stopped = true; }, ...props
            };
            for (const fn of listeners[name] || []) fn(e);
            return e;
        }
    };
}

function signal() {
    const fns = [];
    const fire = (...args) => { for (const fn of [...fns]) fn(...args); };
    fire.connect = fn => fns.push(fn);
    fire.disconnect = (fn) => { const i = fns.indexOf(fn); if (i >= 0) fns.splice(i, 1); };
    fire.count = () => fns.length;
    return fire;
}

function setup() {
    const log = [];
    const doc = target();
    const win = target();
    let dialog = null;
    const element = () => {
        const own = target();
        const children = [];
        return Object.assign(own, {
            style: {}, classList: { add() {}, remove() {} }, children,
            appendChild(child) { children.push(child); child.remove = () => children.splice(children.indexOf(child), 1); },
            querySelector: () => children[0] || null,
            parentNode: { removeChild() { dialog = null; } }
        });
    };
    Object.assign(doc, {
        createElement: element,
        querySelector: () => dialog,
        body: { classList: { add() {}, remove() {} }, insertBefore(el) { dialog = el; } }
    });

    const pending = new Set();
    const player = { cancelLoad() { for (const forget of pending) forget(); } };
    for (const name of ['playing', 'positionUpdate', 'seeking', 'finished', 'updateDuration', 'error', 'paused']) player[name] = signal();
    for (const name of ['setVolume', 'setSubtitleDelay', 'setAspectMode', 'setVideoRectangle', 'pause', 'play', 'setPlaybackRate', 'setAudioStream']) player[name] = () => {};
    player.stop = () => log.push('mpv stop');
    player.load = (url, ...rest) => {
        const callback = rest.at(-1);
        log.push('mpv load ' + url);
        const forget = () => { player.playing.disconnect(settle); player.error.disconnect(settle); pending.delete(forget); };
        const settle = () => { forget(); callback(); };
        player.playing.connect(settle);
        player.error.connect(settle);
        pending.add(forget);
    };

    Object.assign(win, {
        Events,
        api: { player },
        ApiClient: {
            stopActiveEncodings: async id => { log.push('encoding stopped ' + id); },
            ajax: async ({ url }) => { log.push(url); },
            getUrl: (path, query) => path + ' ' + query.liveStreamId
        }
    });
    global.window = win;
    global.document = doc;
    console.debug = console.info = () => {};
    for (const file of ['./mpv-player-base.js', './mpv-video-player.js', './load-canceller.js']) {
        delete require.cache[require.resolve(file)];
        // The scripts share globals in the page; hand the base class over.
        if (file === './mpv-video-player.js') global.MpvPlayerBase = win.MpvPlayerBase;
        require(file);
    }
    win._showTracks = { apply() {} };

    const spinner = { on: false, show() { this.on = true; }, hide() { this.on = false; } };
    // Requests in flight: requests[0].answer() lets the chain go on.
    const requests = [];
    const request = (name, value) => new Promise((resolve) => { requests.push({ name, answer: () => { resolve(value); return flush(); } }); });
    const interceptors = [];
    const playerOf = { };
    const queue = { list: [], index: -1 };

    const pm = {
        _currentPlayer: null, _playNextAfterEnded: true, reports: [], queue,
        async play(options) {
            options.fullscreen = options.fullscreen !== false;
            if (options.fullscreen) spinner.show();
            const items = options.items || await request('items', options.ids.map(item));
            await request('intros');
            const first = items[0];
            first.playOptions = { fullscreen: options.fullscreen, startPositionTicks: options.startPositionTicks };
            return playInternal(first, first.playOptions, () => { queue.list = items; queue.index = 0; });
        },
        nextTrack() {
            const next = queue.list[queue.index + 1];
            if (next) playInternal(next, next.playOptions || {}, () => { queue.index += 1; });
        },
        stop(p) { this._playNextAfterEnded = false; return p.stop(true); },
        changeStream(p, url) {
            p.isChangingStream = true;
            p.streamInfo = { ...p.streamInfo, url, resetSubtitleOffset: false };
            return p.play(p.streamInfo).then(() => { p.isChangingStream = false; });
        }
    };
    const item = id => ({ Id: id, MediaType: id.startsWith('music') ? 'Audio' : 'Video' });

    function playInternal(it, playOptions, started) {
        playOptions.fullscreen = playOptions.fullscreen !== false;
        const options = { ...playOptions, item: it };
        return new Promise((resolve, reject) => { interceptors[0].intercept(options).then(resolve, reject); })
            .then(() => { if (playOptions.fullscreen) spinner.show(); })
            .then(() => request('bitrate'))
            .then(() => chosen(it, playOptions, started).catch(() => { log.push('error dialog'); return Promise.reject(); }))
            .catch(() => spinner.hide());
    }
    function chosen(it, playOptions, started) {
        const p = Object.values(playerOf).find(x => x.canPlayMediaType(it.MediaType) && (!x.canPlayItem || x.canPlayItem(it, playOptions)));
        const active = pm._currentPlayer;
        let ready = Promise.resolve();
        if (active) {
            pm._playNextAfterEnded = false;
            const serverId = active.streamInfo.item.Id;
            Events.off(active, 'stopped', onStopped);
            ready = active.stop(active !== p).then(() => {
                pm.reports.push('stop ' + serverId);
                active.streamInfo = null;
                Events.on(active, 'stopped', onStopped);
                Events.trigger(pm, 'playbackstop', [{ player: active, nextItem: it, nextMediaType: it.MediaType }]);
            });
        }
        return ready.then(() => request('playbackinfo')).then(() => {
            const stream = { url: it.Id, item: it, playMethod: 'Transcode', playSessionId: 's-' + it.Id, liveStreamId: it.live, mediaSource: { MediaStreams: [] } };
            stream.fullscreen = playOptions.fullscreen;
            p.isChangingStream = false;
            p.streamInfo = stream;
            return p.play(stream).then(() => {
                spinner.hide();
                started();
                pm._currentPlayer = p;
                pm._playNextAfterEnded = true;
                pm.reports.push('start ' + it.Id);
            });
        });
    }
    function onStopped() {
        const p = this;
        if (p.isChangingStream) return;
        const next = pm._playNextAfterEnded ? queue.list[queue.index + 1] : null;
        if (p.streamInfo) pm.reports.push('stop ' + p.streamInfo.item.Id);
        if (!next) { queue.list = []; queue.index = -1; }
        Events.trigger(pm, 'playbackstop', [{ player: p, nextItem: next, nextMediaType: next?.MediaType || null }]);
        if (next) {
            pm.nextTrack();
        } else {
            p.streamInfo = null;
            p.destroy();
            if (!pm._currentPlayer || pm._currentPlayer === p) pm._currentPlayer = null;
        }
    }

    const settings = { get: () => 1, set() {} };
    const video = new win._mpvVideoPlayer({
        events: Events, loading: spinner, appSettings: settings, playbackManager: pm,
        appRouter: { showVideoOsd: () => log.push('osd') }, globalize: {}
    });
    const audio = {
        isLocalPlayer: true, src: null, fade: null,
        canPlayMediaType: type => type === 'Audio',
        currentSrc() { return this.src; },
        play(stream) { this.src = stream.url; return Promise.resolve(); },
        stop() { return new Promise((resolve) => { this.fade = () => { this.src = null; resolve(); return flush(); }; }); },
        destroy() { this.src = null; }
    };
    Object.assign(playerOf, { video, audio });
    Events.on(video, 'stopped', onStopped);
    Events.on(audio, 'stopped', onStopped);
    const canceller = new win._loadCanceller({ events: Events, loading: spinner, playbackManager: pm });
    interceptors.push(canceller);

    const answer = async (name) => {
        await flush();
        const i = requests.findIndex(r => r.name === name);
        assert.notStrictEqual(i, -1, `no ${name} request in flight`);
        await requests.splice(i, 1)[0].answer();
    };
    const zoomedIn = async () => { dialog?.fire('animationend'); await flush(); };
    return {
        pm, video, audio, canceller, log, spinner, requests, answer, item, zoomedIn, doc, win, player,
        dialog: () => dialog,
        key: (key, props) => win.fire('keydown', { key, ...props }),
        click: props => win.fire('click', props),
        loads: () => log.filter(l => l.startsWith('mpv load')),
        async start(id) {
            const played = pm.play({ ids: [id] });
            for (const step of ['items', 'intros', 'bitrate', 'playbackinfo']) await answer(step);
            await zoomedIn();
            return played;
        },
        async frame() { player.playing(); await flush(); }
    };
}

function assertIdle(t) {
    assert.strictEqual(t.dialog(), null, 'loading screen gone');
    assert.strictEqual(t.spinner.on, false, 'spinner gone');
    assert.strictEqual(t.canceller.load, null);
    assert.strictEqual(t.pm._currentPlayer, null);
    assert.strictEqual(t.player.playing.count(), 0, 'nobody waits for a first frame');
    assert.ok(!t.log.includes('error dialog'));
}

async function assertPlays(t, id) {
    t.start(id);
    await flush(); await flush(); await flush(); await flush();
    for (let i = 0; i < 10; i++) await flush();
    assert.strictEqual(t.loads().at(-1), 'mpv load ' + id);
    await t.frame();
    assert.strictEqual(t.pm._currentPlayer, t.video);
    assert.strictEqual(t.video.streamInfo.item.Id, id);
    assert.strictEqual(t.pm.reports.at(-1), 'start ' + id);
}

test('a load that is left alone plays', async () => {
    const t = setup();
    await assertPlays(t, 'a');
    assert.strictEqual(t.canceller.load, null);
    // Escape is jellyfin-web's again.
    assert.strictEqual(t.key('Escape').stopped, false);
    assert.strictEqual(t.pm._currentPlayer, t.video);
});

for (const key of ['Escape', 'Backspace']) {
    test(`${key} while mpv opens the file takes everything down`, async () => {
        const t = setup();
        t.start('a');
        for (let i = 0; i < 10; i++) await flush();
        assert.deepStrictEqual(t.loads(), ['mpv load a']);
        assert.strictEqual(t.key(key).stopped, true);
        await flush();
        assertIdle(t);
        assert.strictEqual(t.log.includes('mpv stop'), true);
        assert.ok(t.log.includes('encoding stopped s-a'));
        assert.deepStrictEqual(t.pm.reports, []);
        await assertPlays(t, 'b');
        assert.deepStrictEqual(t.pm.reports, ['start b']);
    });
}

for (const [answered, waiting] of [[[], 'items'], [['items'], 'intros'], [['items', 'intros'], 'bitrate'], [['items', 'intros', 'bitrate'], 'playbackinfo']]) {
    test(`cancelled while waiting for ${waiting}: a late answer plays nothing`, async () => {
        const t = setup();
        const played = t.pm.play({ ids: ['a'] });
        for (const step of answered) await t.answer(step);
        await flush();
        t.key('Escape');
        await played;  // settles for the caller
        assertIdle(t);
        for (let i = 0; i < 5; i++) {
            const held = t.requests.shift();
            if (held) await held.answer();
            await flush();
        }
        assert.deepStrictEqual(t.loads(), []);
        assertIdle(t);
    });

    test(`cancelled while waiting for ${waiting}: a late answer leaves the next video alone`, async () => {
        const t = setup();
        t.pm.play({ ids: ['a'] });
        for (const step of answered) await t.answer(step);
        await flush();
        t.key('Escape');
        const [held] = t.requests.splice(0);
        await assertPlays(t, 'b');
        await held.answer();
        for (let i = 0; i < 5; i++) { await t.requests.shift()?.answer(); await flush(); }
        assert.deepStrictEqual(t.loads(), ['mpv load b']);
        assert.strictEqual(t.video.streamInfo.item.Id, 'b');
        assert.strictEqual(t.pm._currentPlayer, t.video);
        assert.deepStrictEqual(t.pm.reports, ['start b']);
    });
}

test('a click cancels, but not the second half of a double click', async () => {
    const t = setup();
    t.pm.play({ ids: ['a'] });
    for (const step of ['items', 'intros', 'bitrate', 'playbackinfo']) await t.answer(step);
    t.click();
    assert.notStrictEqual(t.dialog(), null);
    await t.zoomedIn();
    t.click({ detail: 0 });
    assert.notStrictEqual(t.dialog(), null);
    t.click();
    assertIdle(t);
});

test('cancelled during the zoom: mpv is never asked to load', async () => {
    const t = setup();
    t.pm.play({ ids: ['a'] });
    for (const step of ['items', 'intros', 'bitrate', 'playbackinfo']) await t.answer(step);
    const dialog = t.dialog();
    t.key('Escape');
    dialog.fire('animationend');
    await flush();
    assert.deepStrictEqual(t.loads(), []);
    assertIdle(t);
});

test('leaving the page cancels a video but not music', async () => {
    const t = setup();
    t.pm.play({ ids: ['a'] });
    t.doc.fire('viewshow');
    await t.answer('items');
    await t.answer('intros');
    assert.deepStrictEqual(t.requests, []);
    assertIdle(t);

    t.pm.play({ ids: ['music'] });
    t.click();
    t.doc.fire('viewshow');
    for (const step of ['items', 'intros', 'bitrate', 'playbackinfo']) await t.answer(step);
    assert.strictEqual(t.pm._currentPlayer, t.audio);
});

test('playing something else replaces the load', async () => {
    const t = setup();
    t.pm.play({ ids: ['a'] });
    await t.answer('items');
    const [held] = t.requests.splice(0);
    await assertPlays(t, 'b');
    await held.answer();
    assert.deepStrictEqual(t.loads(), ['mpv load b']);
    assert.deepStrictEqual(t.requests, []);
});

async function twoEpisodes() {
    const t = setup();
    t.pm.play({ ids: ['a', 'b'] });
    for (const step of ['items', 'intros', 'bitrate', 'playbackinfo']) await t.answer(step);
    await t.zoomedIn();
    await t.frame();
    assert.deepStrictEqual(t.pm.reports, ['start a']);
    return t;
}

for (const steps of [[], ['bitrate'], ['bitrate', 'playbackinfo']]) {
    test(`Escape while the next episode loads, after ${steps.length} answers, ends playback`, async () => {
        const t = await twoEpisodes();
        t.player.finished();
        for (const step of steps) await t.answer(step);
        await flush();
        assert.strictEqual(t.key('Escape').stopped, true);
        await flush();
        assertIdle(t);
        assert.deepStrictEqual(t.pm.queue.list, []);
        for (const r of t.requests.splice(0)) await r.answer();
        assertIdle(t);
        // jellyfin-web may report the end of 'a' twice; 'b' never started.
        assert.ok(!t.pm.reports.some(r => r.endsWith(' b')));
        await assertPlays(t, 'c');
    });
}

test('Escape leaves an episode playing while the next is only being looked up', async () => {
    const t = await twoEpisodes();
    t.pm.nextTrack();
    await flush();
    assert.strictEqual(t.key('Escape').stopped, false);
    assert.strictEqual(t.pm._currentPlayer, t.video);
    // Leaving the player then does cancel the next one.
    t.pm.stop(t.video);
    await flush();
    await t.answer('bitrate');
    assertIdle(t);
    assert.deepStrictEqual(t.loads(), ['mpv load a']);
});

test('Escape while a playing video is reopened stops it and reports it', async () => {
    const t = await twoEpisodes();
    t.pm.changeStream(t.video, 'a2');
    await flush();
    assert.strictEqual(t.loads().at(-1), 'mpv load a2');
    t.key('Escape');
    await flush();
    assertIdle(t);
    assert.deepStrictEqual(t.pm.reports, ['start a', 'stop a']);
    await assertPlays(t, 'c');
});

test('cancelling a video that music is fading out for frees the music player', async () => {
    const t = setup();
    t.pm.play({ ids: ['music'] });
    for (const step of ['items', 'intros', 'bitrate', 'playbackinfo']) await t.answer(step);
    t.pm.play({ ids: ['a'] });
    for (const step of ['items', 'intros', 'bitrate']) await t.answer(step);
    t.key('Escape');
    await t.audio.fade();
    assert.strictEqual(t.pm._currentPlayer, null);
    for (const r of t.requests.splice(0)) await r.answer();
    assertIdle(t);
    await assertPlays(t, 'b');
});

test('a cancelled live stream is closed on the server', async () => {
    const t = setup();
    t.pm.play({ items: [{ ...t.item('tv'), live: 'L1' }] });
    for (const step of ['intros', 'bitrate', 'playbackinfo']) await t.answer(step);
    await t.zoomedIn();
    t.key('Escape');
    assert.ok(t.log.includes('LiveStreams/Close L1'));
});

test('Backspace in a text field stays a Backspace', async () => {
    const t = setup();
    t.pm.play({ ids: ['a'] });
    await flush();
    assert.strictEqual(t.key('Backspace', { target: { closest: () => ({}) } }).stopped, false);
    assert.notStrictEqual(t.canceller.load, null);
});
