# Settings pictures

Use a Windows machine with Python 3.10+, Pillow, OpenCV (`pip install opencv-python`), Segoe UI and Visual Studio (it builds encode.cpp, which has Windows encode the clips). From the repository root run

~~~powershell
cargo build -p deskboxes --features settings-art
python tools/art/previews.py
~~~

The debug build reads an explicit fixture in a temporary profile on a private Windows desktop. It records display lists with the app’s actual box, icon, search, widget and wallpaper painters. No screenshots, personal files or Explorer changes are needed. The clock and calendar show the time of the build. Only sample data appears in the illustrations.

Home uses two drawn boxes with two icons each so the labels stay legible in the narrow banner. Locks shows the same drag twice, first locked and then unlocked. Its dashed outline marks the intended destination.

The script adds the pointer, keycaps and transitions. The saved layout card, split views, file routes, keycaps and example Photos window are illustrations. Pointer targets come from the desktop’s hit rectangles in targets.json and targets_l.json. Keep the initial frames legible with motion disabled. The two sides of each feature toggle and its corresponding tile intentionally share a scene. Page and tile videos use identical timings at 30 fps. Posters come from each encoded first frame. A box is as wide as its columns (80 each) plus 12, so no empty space shows beside its icons. A scene with room to spare can be drawn larger with `zoom`; its rectangles are then on a canvas that much smaller than 640 x 360. CARGO_TARGET_DIR is honored. Use `--reuse` to re-encode from existing PNGs in `tools/art/out` after editing just the motion. Rebuild the shell host to copy the results.

## Languages

`--lang pl` (both scripts) makes the Polish pictures, `NAME_pl` and `NAME_l_pl`: the app draws them in Polish and with Polish dates, and `PL` in previews.py and `WORDS` in gallery.py say what the sample data is called. A new word in a scene goes there too. Settings takes the picture of its language (`ArtFile` in Settings.cpp), and the one without an ending where there is none, as for pictures with nothing to read in them.

## Widget gallery and Appearance pages

~~~powershell
cargo build -p deskboxes --features settings-art
python tools/art/gallery.py [--lang pl] [--stills] [KIND ...]
~~~

Draws each widget of the gallery with sample data (widgets.rs, samples/), the box looks, the tab styles, and the photographs and icons behind the samples on the Appearance pages. The time in them is always the same, so a run changes only what changed in the app. Without `--stills` it also makes the clip each widget plays when pointed at (`story` in gallery.py). A clip begins and ends as its still picture, which is the clip's first frame as decoded. OpenCV reads that frame back.

## Photography

Nature photographs from [Unsplash](https://unsplash.com/license), framed at 16∶9 (32∶9 for Home) and adjusted for exposure. WALLS in previews.py pairs the dark and light photographs by feature.

* ridge — [Dmytro Koplyk](https://unsplash.com/photos/layered-blue-mountains-under-a-cloudy-sky-ODcUS4Nqhjg)
* peaks — [Marek Piwnicki](https://unsplash.com/photos/a-mountain-range-covered-in-snow-at-sunset-ycHhgGJuvhE)
* sakura — [De An Sun](https://unsplash.com/photos/pink-cherry-blossoms-on-dark-background-Nckk1H_yrOY)
* bloom — [Viktorija Demjanenko](https://unsplash.com/photos/a-beautiful-cherry-blossom-tree-with-vibrant-pink-flowers-DueIKEVvlfg)
* dusk — [W.S. Coda](https://unsplash.com/photos/green-grass-field-during-sunset-vho6zT9D_c8)
* dawn — [Mario Beducci](https://unsplash.com/photos/golden-sunrise-over-rolling-hills-and-fields-S6ewxwra4FU)
* lake — [eldhose kuriyan](https://unsplash.com/photos/mountains-at-sunset-with-colorful-clouds-over-water-lXiU_b9hMb4)
* spring — [Arinal Izzah](https://unsplash.com/photos/blooming-cherry-trees-in-a-scenic-park-with-mountains-7yJsSalH-zw)
* alpine — [Jade Gray](https://unsplash.com/photos/snow-capped-mountains-at-sunset-with-a-sunlit-peak-Mz_I12pSad8)
* meadow — [carlo marzetti](https://unsplash.com/photos/a-grassy-field-with-trees-and-hills-in-the-background-j5zuMYe4oeE)
* orchard — [De An Sun](https://unsplash.com/photos/pink-cherry-blossoms-on-dark-background-Nckk1H_yrOY)
* petals — [AJ](https://unsplash.com/photos/pink-flowers-McsNra2VRQQ)
* milkyway — [Ryan Hutton](https://unsplash.com/photos/worms-eye-view-of-trees-during-night-time-Jztmx9yqjBw)
* silk — [Guillaume Galtier](https://unsplash.com/photos/white-clouds-3YrppYQPoCI)
* cascade — [Robert Lukeman](https://unsplash.com/photos/waterfalls-at-daytime-zNN6ubHmruI)
* terraces — [Jade Gray](https://unsplash.com/photos/a-green-valley-with-hills-TQNsFUXLjh0)
* sand — [Mike Iukhtenko](https://unsplash.com/photos/sand-dune-zuueig1w8WI)
* pines — [Kyle Glenn](https://unsplash.com/photos/green-leafed-pine-trees-SrASYZZpyjw)
* mist — [Philipp](https://unsplash.com/photos/a-foggy-forest-filled-with-lots-of-trees-upR8raSXvwg)
* afterglow — [Ernest Brillo](https://unsplash.com/photos/clouds-illuminated-with-sunlight-at-sunset-Qi8CvonsYnM)
* lagoon — [Johny Goerend](https://unsplash.com/photos/green-pine-trees-near-lake-and-mountain-under-blue-sky-during-daytime-d1RdmSz2K4U)
* maples — [Konstantin Dyadyun](https://unsplash.com/photos/brown-trees-on-brown-field-during-daytime-50hhiZf9vI0)
* sunbeam — [Johannes Plenio](https://unsplash.com/photos/forest-heat-by-sunbeam-RwHv7LgeC7s)
* horizon — [Philipp](https://unsplash.com/photos/a-view-of-a-mountain-range-at-sunset-Lmp2tMIY0bE)
* gypsum — [Royce Fonseca](https://unsplash.com/photos/white-sand-dunes-with-a-distant-mountain-range-48bRZya67Po)
* aurora — [Federico Di Dio photography](https://unsplash.com/photos/green-aurora-lights-during-night-time-JWHSIG1kM2c)
* lupines — [Look Up Look Down Photography](https://unsplash.com/photos/turquoise-lake-with-purple-and-white-lupins-in-foreground-JUx3hPMNXLg)
* swell — [William Veitch](https://unsplash.com/photos/a-powerful-ocean-wave-breaking-with-white-spray-bFXSxCJhzY0)
* tide — [Matt Paul Catalano](https://unsplash.com/photos/white-and-blue-ocean-waves-0QEG_xOoY7Y)
* stars — [Chan Hoi](https://unsplash.com/photos/milky-way-over-dark-mountain-silhouettes-uj-w-v7OFT4)
* lavender — [Antony BEC](https://unsplash.com/photos/lavender-fields-in-valensole-france-nD9tEn63suc)
* night — [enrico bet](https://unsplash.com/photos/landscape-photography-of-mountain-range-at-night-TSw0ua31yeQ)
* sea — [Matt Hardy](https://unsplash.com/photos/body-of-water-under-sky-6ArTTluciuA)
* violet — [Héctor J. Rivas](https://unsplash.com/photos/a-beautiful-lavender-field-at-sunset-with-distant-mountains-vRLz5so6Zok)
* forest — [Jeffrey  Workman](https://unsplash.com/photos/long-exposure-photo-of-lake-with-waterfall-at-daytime-YvkH8R1zoQM)
* green — [Dawid Zawiła](https://unsplash.com/photos/panorama-photography-of-green-hills-L3sh5N6Lqzo)
* midnight — [Jackson Hendry](https://unsplash.com/photos/silhouette-of-trees-near-body-of-water-under-sky-with-stars-eodA_8CTOFo)
* grass — [Spencer DeMera](https://unsplash.com/photos/lush-green-rolling-hills-under-a-cloudy-blue-sky-qZ4XVhpXGKQ)
* brook — [Mike Lewis HeadSmart Media](https://unsplash.com/photos/waterfall-at-daytime-waAAaeC9hns)
* sahara — [Wolfgang Hasselmann](https://unsplash.com/photos/rolling-sand-dunes-in-desert-landscape-pVr6wvUneMk)
* flower — [Kiriakos Verros](https://unsplash.com/photos/delicate-pink-cherry-blossoms-on-a-branch-YljyOLIE_N0)
* pool — [Char Beck](https://unsplash.com/photos/lake-and-mountain-landscape-photographyh-tfuqe_2T7_s)
* reflection — [Pascal Debrunner](https://unsplash.com/photos/lake-reflecting-trees-and-mountains-at-sunset-_JS8-6Nm_6o)
* harvest — [Irina Iriser](https://unsplash.com/photos/landscape-photo-of-grass-field-during-dusk-2KE91Ne4rwM)
