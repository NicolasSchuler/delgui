// GitHub uses the device preference. mdBook also lets readers choose a theme
// independently, so keep the full-size link and its picture on that theme.
(() => {
    const pictures = document.querySelectorAll('main a > picture');
    if (!pictures.length) return;

    const root = document.documentElement;
    function syncScreenshots() {
        const dark = getComputedStyle(root).colorScheme === 'dark';
        for (const picture of pictures) {
            const source = picture.querySelector('source');
            const img = picture.querySelector('img');
            if (!source || !img) continue;
            source.media = dark ? 'all' : 'not all';
            picture.parentElement.href = dark ? source.srcset : img.src;
        }
    }

    syncScreenshots();
    new MutationObserver(syncScreenshots).observe(root, {attributeFilter: ['class']});
})();
