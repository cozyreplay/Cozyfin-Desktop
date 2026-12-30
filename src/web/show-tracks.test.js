// Unit tests for the tracks remembered per show. Run with:
//
//     node --test src/web/show-tracks.test.js
//
// (or `just test-js`).
const test = require('node:test');
const assert = require('node:assert');

const streams = [
    { Type: 'Audio', Index: 1, Language: 'eng', DisplayTitle: 'English' },
    { Type: 'Audio', Index: 2, Language: 'jpn', DisplayTitle: 'Japanese' }
];
const episode = { ServerId: 's', SeriesId: 'show' };

function setup() {
    const storage = {};
    const main = { rememberShowTracks: true };
    console.debug = () => {};
    global.window = {
        jmpInfo: { settings: { main } },
        MpvPlayerBase: class {},
        localStorage: {
            getItem: key => storage[key] ?? null,
            setItem: (key, value) => { storage[key] = value; }
        }
    };
    delete require.cache[require.resolve('./mpv-video-player.js')];
    require('./mpv-video-player.js');
    const choose = index => window._showTracks.save(episode, 'Audio', index, { MediaStreams: streams });
    const played = () => {
        const mediaSource = { MediaStreams: streams, DefaultAudioStreamIndex: 1 };
        window._showTracks.apply({ item: episode, mediaSource, playMethod: 'DirectPlay' });
        return mediaSource.DefaultAudioStreamIndex;
    };
    return { main, storage, choose, played };
}

test('a show plays with the track chosen for it', () => {
    const t = setup();
    t.choose(2);
    assert.strictEqual(t.played(), 2);
});

test('turned off, choices are neither used nor recorded, and are kept', () => {
    const t = setup();
    t.choose(2);
    t.main.rememberShowTracks = false;
    assert.strictEqual(t.played(), 1);
    t.choose(1);
    t.main.rememberShowTracks = true;
    assert.strictEqual(t.played(), 2);
});
