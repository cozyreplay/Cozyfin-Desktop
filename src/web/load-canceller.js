(function() {
    // A cancelled step of jellyfin-web's play chain is left waiting for good.
    // Rejecting it instead would show an error, retry as a transcode, or
    // report the item to the server as started.
    const NEVER = new Promise(() => {});

    // Follows a video from the request to play it until its first frame, so
    // that it can be called off anywhere in between: by Escape or Backspace,
    // by a click, or by leaving the page.
    //
    // It is a preplay interceptor because that is the one step of the chain
    // every item passes through, whether asked for or next in the queue.
    //
    // A load is:
    //   overPage   nothing was on screen but the page it was started from
    //   dismissed  clicked away before it was known to be a video
    //   stream     what the player was given, once it got that far
    //   change     the playing item is reopened (transcoded seek, other track)
    class loadCanceller {
        constructor({ events, loading, playbackManager }) {
            this.name = 'Load Canceller';
            this.type = 'preplayintercept';
            this.id = 'loadCanceller';
            // Ahead of other interceptors: 10.x sorts by order, 12 by priority.
            this.order = -1;
            this.priority = -1;

            this.events = events;
            this.loading = loading;
            this.pm = playbackManager;
            this.load = null;
            // Queue item -> its latest load.
            this.loads = new WeakMap();
            // Set for the one synchronous step in which jellyfin-web reads the
            // options tagged with a load; see tag().
            this.asked = null;
            this.arriving = null;

            window._loadCancellerInstance = this;
            this.wrapPlay();
            this.bindEvents();
        }

        get video() { return window._mpvVideoPlayerInstance; }

        // jellyfin-web copies `fullscreen` from one options object to the next
        // right before the step that uses the copy, so reading it says which
        // load that step belongs to.
        tag(options, slot, load) {
            let value = options.fullscreen;
            Object.defineProperty(options, 'fullscreen', {
                configurable: true,
                enumerable: true,
                get: () => {
                    this[slot] = load;
                    queueMicrotask(() => { if (this[slot] === load) this[slot] = null; });
                    return value;
                },
                set: (v) => { value = v; }
            });
        }

        wrapPlay() {
            const pm = this.pm;
            const play = pm.play;
            pm.play = (options) => {
                const remote = pm._currentPlayer && !pm._currentPlayer.isLocalPlayer;
                // Theme songs and the like play behind the page.
                if (remote || options.fullscreen === false) return play.call(pm, options);

                const own = { ...options };
                // Items of its own, so that an item stands for one load.
                if (own.items) own.items = own.items.map(item => ({ ...item }));
                const load = this.begin();
                load.isVideo = own.items?.[own.startIndex || 0]?.MediaType === 'Video';
                this.tag(own, 'asked', load);

                const cancelled = new Promise((resolve) => { load.settle = resolve; });
                const played = play.call(pm, own);
                const over = () => { if (this.load === load && !load.stream) this.load = null; };
                played.then(over, over);
                return Promise.race([played, cancelled]);
            };
        }

        bindEvents() {
            const { events, pm } = this;

            events.on(pm, 'playbackcancelled', () => {
                if (this.load && !this.load.stream) this.load = null;
            });
            events.on(pm, 'playbackstop', (e, info) => {
                // The previous player has made way for a load that was
                // cancelled meanwhile (music fades out first).
                if (info?.nextItem && this.loads.get(info.nextItem)?.cancelled) {
                    this.finish(info.player);
                } else if (!info?.nextMediaType && this.load && !this.load.overPage) {
                    // Playback ended with the next item still loading.
                    this.cancel(this.load);
                }
            });

            window.addEventListener('keydown', (e) => {
                if (e.key !== 'Escape' && e.key !== 'Backspace') return;
                if (e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return;
                if (e.key === 'Backspace' && e.target?.closest?.('input, textarea, select, [contenteditable]')) return;
                if (!this.load || this.isPlayingAnother()) return;
                e.preventDefault();
                e.stopImmediatePropagation();
                this.cancel(this.load);
            }, true);

            window.addEventListener('click', (e) => {
                // An Enter press on a button is a click with detail 0.
                if (e.button !== 0 || e.detail === 0 || !this.load?.overPage) return;
                // Until the loading screen has zoomed in, a click on it is the
                // second half of a double click on the item.
                if (this.load.stream && !this.load.ready) return;
                this.dismiss(this.load);
            }, true);

            document.addEventListener('viewshow', () => {
                if (this.load) {
                    this.dismiss(this.load);
                } else if (this.pm._currentPlayer === this.video && this.video?.currentSrc() === null) {
                    // Left between two items, before the next began loading.
                    this.finish(this.video);
                }
            });
        }

        begin() {
            if (this.load) this.supersede(this.load);
            this.load = {
                overPage: !this.video || this.pm._currentPlayer !== this.video,
                settle: () => {}
            };
            return this.load;
        }

        // The item before this one is still playing.
        isPlayingAnother() {
            return !this.load.overPage && !this.load.stream && this.video.currentSrc() !== null;
        }

        // Interceptor entry point: the item to play is known.
        intercept(options) {
            let load = this.asked;
            this.asked = null;
            if (options.fullscreen === false) return Promise.resolve();
            if (!load) load = this.begin();
            if (load.cancelled) return NEVER;

            const item = options.item;
            if (item.MediaType !== 'Video') {
                if (this.load === load) this.load = null;
                return Promise.resolve();
            }
            load.isVideo = true;
            this.loads.set(item, load);
            if (load.dismissed) {
                this.cancel(load);
                return NEVER;
            }
            return Promise.resolve();
        }

        // jellyfin-web asks whether the player can play the item, and stops
        // what is playing right after. Throwing ends a cancelled load silently.
        choosing(item, playOptions) {
            const load = this.loads.get(item);
            if (!load || !playOptions) return;
            if (load.cancelled) throw new Error('playback was cancelled');
            this.tag(playOptions, 'arriving', load);
        }

        // The player is given a stream. Returns its load, or null when that
        // was cancelled and the stream must not be played.
        arrive(stream) {
            let load = this.arriving;
            this.arriving = null;
            if (stream.resetSubtitleOffset === false) load = null;  // set by changeStream only
            if (load?.cancelled) {
                this.release(stream);
                return null;
            }
            if (!load) {
                load = { change: true, settle: () => {} };
                if (this.load) this.supersede(this.load);
            }
            load.stream = stream;
            this.load = load;
            return load;
        }

        // The first frame is up, or loading failed.
        done() { this.load = null; }

        // The player is told to stop for good. Returns true when cancelling
        // the load already did all of it.
        stopping() {
            const load = this.load;
            if (!load || load.overPage && !load.stream) return false;
            if (load.change) {
                this.drop(load);
                this.video.isChangingStream = false;
                return false;
            }
            return this.cancel(load);
        }

        // Cancels a load that something else than the user's Escape ended.
        dismiss(load) {
            if (load.overPage && !load.isVideo) {
                // Music may go on loading while the user moves on; whether it
                // is music is known once the interceptor runs.
                load.dismissed = true;
                return;
            }
            if (!this.isPlayingAnother()) this.cancel(load);
        }

        drop(load) {
            load.cancelled = true;
            if (this.load === load) this.load = null;
            if (load.stream) window.api.player.cancelLoad();
            load.settle();
        }

        // Another item takes its place, using the player as it is.
        supersede(load) {
            this.drop(load);
            if (!load.stream || load.change) return;
            this.release(load.stream);
            if (this.pm._currentPlayer !== this.video) this.video.abandonLoad();
        }

        // Returns whether the current player was stopped with it.
        cancel(load) {
            console.info('[Media] loading cancelled');
            this.drop(load);
            this.loading.hide();
            if (load.change) {
                // The item had been playing: an ordinary stop, which reports
                // the position reached.
                this.video.isChangingStream = false;
                this.pm.stop(this.video);
                return true;
            }
            if (load.stream) {
                this.release(load.stream);
                this.video.abandonLoad();
            }
            const current = this.pm._currentPlayer;
            if (!current?.isLocalPlayer || current.currentSrc() !== null) return false;
            this.finish(current);
            return true;
        }

        // Has jellyfin-web clear the queue and leave the player page, for a
        // player that has stopped but was to go on with another item.
        finish(player) {
            this.pm._playNextAfterEnded = false;
            // What it played last has been reported already.
            player.streamInfo = null;
            player.isChangingStream = false;
            this.events.trigger(player, 'stopped', [{}]);
        }

        // Ends the server's side of a stream that never started playing.
        release(stream) {
            const client = window.ApiClient;
            if (!client) return;
            const failed = (e) => console.warn('[Media] cancelled stream not released:', e);
            if (stream.playMethod === 'Transcode' && stream.playSessionId) {
                client.stopActiveEncodings(stream.playSessionId).catch(failed);
            }
            if (stream.liveStreamId) {
                client.ajax({
                    type: 'POST',
                    url: client.getUrl('LiveStreams/Close', { liveStreamId: stream.liveStreamId })
                }).catch(failed);
            }
        }
    }

    loadCanceller.NEVER = NEVER;
    window._loadCanceller = loadCanceller;
    console.debug('[Media] loadCanceller class installed');
})();
