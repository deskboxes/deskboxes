# Settings pictures

Use a Windows machine with Python 3.10+, Pillow, Segoe UI and FFmpeg with libx264 on PATH. From the repository root run

~~~powershell
cargo build -p deskboxes --features settings-art
python tools/art/previews.py
~~~

The debug build reads an explicit fixture in a temporary profile on a private Windows desktop. It records display lists with the app’s actual box, icon, search, widget and wallpaper painters. No screenshots, personal files or Explorer changes are needed. The clock and calendar show the time of the build. Only English sample data appears in the illustrations.

The script adds the pointer, keycaps and transitions. The saved layout thumbnail, example app window and incoming spreadsheet are illustrative. Page and tile videos use identical timings at 30 fps. Posters come from each encoded first frame. Use `--reuse` to re-encode from existing PNGs in `tools/art/out` after editing just the motion. Rebuild the shell host to copy the results.

## Photography

Nature photographs from [Unsplash](https://unsplash.com/license), framed once at 16∶9 and adjusted for exposure.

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
