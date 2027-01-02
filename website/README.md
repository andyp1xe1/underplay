# Website

A static page without a build step. To see it, run this command and open <http://localhost:8080>.

```sh
python3 -m http.server -d website 8080
```

It is at <https://underplay.chillguys.studio>, as a Cloudflare Worker with only static files. A change
on `main` publishes it, with `.github/workflows/website.yml`. `.assetsignore` lists the files that are not
published.

| File        | Contents                                                              |
| ----------- | --------------------------------------------------------------------- |
| `index.html`| Text of the page                                                      |
| `style.css` | Styles of the page, the laptop, the TV and the demo                   |
| `scene.js`  | The demo: a small version of the application, and the TV it controls   |
| `dither.js` | Dithering: the light on the walls, the stripe and the wallpaper       |
| `video.js`  | The video in the window that goes to the TV, a Game of Life           |
| `graph.js`  | The crates as a map of regions, with code for each way to use them     |
| `life.js`   | The Game of Life that runs on the map and in the video                |
| `fonts`     | IBM Plex Mono, under the SIL Open Font License                    |

The demo has the texts, sizes and colors of `apps/desktop/qml`, without its settings. The bar in the corner
stands for the one of the system, where a TV that is on is a speaker with its own name. Without the laptop, the
TV shows it. The wallpaper moves on the screen that plays sound, and is greyer on the
other one.

Below 1200 pixels,
there is no laptop, and the demo shows only the application and the TV, which get smaller together. Below 560
pixels, the application has no picture and no visible status, so that its text stays readable.

The map in `graph.js` has four shapes: wide, medium up to 960 pixels, broad up to 640 pixels, and tall
up to 460 pixels. `style.css` changes at 640 pixels too.

The code in `graph.js` is a short form of the examples `tv`, `pictures` and `cast` in `crates`.
