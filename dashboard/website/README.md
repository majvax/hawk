# The website

What Hawk is, at `/`, and the docs at `/docs`. The page is in
[src/website](../src/website), in the dashboard's own styles.

```sh
bun run dev:website      # with live reload
bun run build:website    # into dist-website/
```

## The film

The page opens with one 3D shot that the scroll moves through. `film.py`
builds the whole scene, from the mark in `public/favicon.svg` and two pictures
in `docs/images`, and `render-film.sh` renders it in Blender (5.3 here) and
turns the frames into the AVIF files in `src/website/film/`.

```sh
website/render-film.sh wide    # for screens wider than tall
website/render-film.sh tall    # for phones
```

It's slow, and picks up where it stopped. To try a change, render only the
frames the camera rests on, small:

```sh
blender -b --factory-startup -P website/film.py -- --out /tmp/film --frames 0,60,120,180 --percent 50 --samples 32
```
