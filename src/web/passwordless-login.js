(function() {
    if (!window.jmpInfo.settings.main.passwordlessSignIn) return;

    // Clicking a profile without a password signs it in.
    //
    // jellyfin-web does that itself when the server says the profile has no
    // password. From Jellyfin 12 on, servers say every profile has one, so the
    // only way to know is to try an empty password. The answer is written on
    // the card and the click repeated: jellyfin-web then signs in, or shows its
    // password form, by its own code.
    const PROFILE = '#loginPage #divUsers .card';

    // Profiles that refused an empty password. The server counts refusals and
    // may be set to lock a profile after a few, so each is only asked once.
    const storageKey = () => `cozyfin.passwordProfiles.${window.ApiClient.serverId()}`;
    const refused = () => {
        try {
            return new Set(JSON.parse(window.localStorage.getItem(storageKey())));
        } catch (e) {
            console.warn('[Login] unreadable password profiles:', e);
            return new Set();
        }
    };
    const remember = (names) => window.localStorage.setItem(storageKey(), JSON.stringify([...names]));
    // The server ignores case in names, and the form takes them as typed.
    const nameKey = (name) => name.trim().toLowerCase();

    // The profile being asked about; a later click takes over.
    let asking = null;
    let repeating = false;

    async function acceptsEmptyPassword(client, name) {
        try {
            // Not client.authenticateUserByName: that also makes the profile
            // the current one, which is left to jellyfin-web's own sign-in.
            // Its token replaces the one from here, as the device is the same.
            await client.ajax({
                type: 'POST',
                url: client.getUrl('Users/AuthenticateByName'),
                data: JSON.stringify({ Username: name, Pw: '' }),
                contentType: 'application/json',
                dataType: 'json'
            });
            return true;
        } catch (e) {
            if (e?.status === 401) remember(refused().add(nameKey(name)));
            else console.warn('[Login] could not check for a password:', e);
            return false;
        }
    }

    // Capture phase on window: runs before any jellyfin-web handler.
    window.addEventListener('click', async (e) => {
        if (repeating) return;
        const card = e.target.closest(PROFILE);
        if (!card) {
            // Any other choice on the page, such as manual login, wins.
            asking = null;
            return;
        }
        const profile = card.querySelector('.cardContent');
        const name = profile?.getAttribute('data-username');
        const client = window.ApiClient;
        if (!name || !client || profile.getAttribute('data-haspw') === 'false'
            || Number.parseInt(client.serverVersion(), 10) < 12
            || refused().has(nameKey(name))) {
            asking = null;
            return;
        }

        e.preventDefault();
        e.stopImmediatePropagation();
        if (asking === card) return;
        asking = card;
        const open = await acceptsEmptyPassword(client, name);
        if (asking !== card) return;
        asking = null;
        // The page may have been left without a click.
        if (!card.isConnected || !card.closest('#loginPage:not(.hide)')) return;
        if (open) profile.setAttribute('data-haspw', 'false');
        repeating = true;
        try {
            card.click();
        } finally {
            repeating = false;
        }
    }, true);

    // Signing in through the form with no password means it may have been
    // removed: ask again at the next click.
    window.addEventListener('submit', (e) => {
        const form = e.target.closest('#loginPage .manualLoginForm');
        if (!form || !window.ApiClient || form.querySelector('#txtManualPassword').value) return;
        const names = refused();
        if (names.delete(nameKey(form.querySelector('#txtManualName').value))) remember(names);
    }, true);

    console.debug('[Login] passwordless login installed');
})();
