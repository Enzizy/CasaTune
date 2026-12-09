# LiveKit Egress with Chrome's font cache prebuilt.
#
# Chrome bundles a newer fontconfig than the image ships a cache for, so in
# every new container its first launch scans all ~2,500 fonts. On a busy or
# idle-cold server that can push past Egress's 20-second page-load limit and
# the first livestream fails. Building the cache here, as the egress user,
# makes every container start with it.
#
# To pick up a newer LiveKit Egress: docker compose build --pull egress
FROM livekit/egress:latest

RUN /opt/google/chrome/chrome --headless=new --no-sandbox --disable-gpu \
        --user-data-dir=/tmp/warm-profile --dump-dom about:blank > /dev/null 2>&1 \
    ; rm -rf /tmp/warm-profile \
    && ls "$HOME/.cache/fontconfig" | grep -q 'cache-1[0-9]$'
