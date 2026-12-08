Warp 1.2.3.1
============

Warp runs an Xbox Series title, from files you supply, on Linux
through Proton.
You must own the game. This package contains no game files.

Warp is a fork of larp (https://github.com/larpcity/larp). It adds fixes
and defaults that were tested on Linux. Like larp, it is free software
under the GPL, version 3 or later.
Source code: https://github.com/Lumice/larp-linux (GPL-3.0-or-later).


What is tested
--------------

Tested: Linux with an NVIDIA card and GE-Proton, on the system below.
Other NVIDIA cards with enough video memory should work.

Tested on:

  CPU:     AMD Ryzen 5 7600X (6 cores / 12 threads)
  GPU:     NVIDIA GeForce RTX 5070 12 GB (driver 620.70.06)
  RAM:     32 GB DDR5
  Proton:  GE-Proton11-17

Untested, may not run: AMD cards and the Steam Deck. Nobody has tried this
package on them. The Steam Deck is likely too weak for this game, even if
it starts. Reports are welcome.

Experimental and untested: Windows. The release has a separate Windows
zip; see its README-WINDOWS.txt. This package is for Linux only. For a
Windows build that people test on Windows, use upstream larp's release:
https://github.com/larpcity/larp/releases

Warp carries upstream's fixes for AMD cards, switched on for AMD cards
only: BVH builder fences, first-lane heap indices in pixel shaders,
size-query heap indices kept apart (amdxc64 crashes), killed pixels
leaving at the kill, coherent views, loop-exit and join-edge forms, and
pipelines that survive the driver's compiler crashes (most on Windows
only; under Proton the translation stays as before); AMD Anti-Lag 2 in
F10 (off by default, shown on AMD cards only); handhelds and APUs with
unified memory detected (fewer workers, smaller copy feeds; LARP_UMA and
LARP_UMA_SINGLE_COPY override); opt-in switches LARP_FSR_VERSION,
LARP_FSR_FG_VERSION, LARP_HOST_MAX_WAVE and LARP_EVEN_PACING. NVIDIA cards
run as before. We have not tested any of this on AMD hardware, so AMD
cards stay untested.


What you need
-------------

1. The game folder. It contains game_scarlett_master.exe.
2. Steam with GE-Proton 11-16 or newer, or Proton Experimental. We tested
   GE-Proton11-17.
3. winetricks, curl and unzip.
4. umu-launcher (recommended). Without it, Warp starts Proton's own
   script, which needs python3.


First start on a Linux desktop
------------------------------

1. Extract the zip to a folder of your choice.
2. Open a terminal in that folder.
3. Run the setup once:

     ./linux/setup.sh

   The setup makes a Proton prefix in ~/.local/share/larp. It installs
   Microsoft's d3dcompiler_47 with winetricks. It downloads DLSS (NVIDIA
   cards), FSR (other cards) and SDL3 from their makers. It compares each
   download with the SHA-256 hash in THIRD-PARTY.txt and keeps only a file
   that matches. If a download fails, the game still starts without that
   part.

4. Start the game and give the game folder:

     ./play.sh ~/Games/YourGame

   Warp saves the folder. Later, start the game with ./play.sh only.

To see what a start will use, without starting the game, run:

     ./play.sh --print-env


Start from Steam
----------------

1. Do steps 1 to 4 of "First start on a Linux desktop".
2. In Steam, select "Add a Non-Steam Game" and select play.sh.
3. Do not set a compatibility tool on that shortcut. play.sh starts Proton
   itself.

The Steam Deck is not tested (see "What is tested").


Options
-------

larp-options.ini (beside the bin folder) holds a short list of options.
Delete a line to get its default.

  preset      auto picks a row by the video memory of your card: 16gb, 12gb
              or 8gb. Only 12gb is tested. (There is also an untested deck
              row, which auto picks on a Steam Deck.)
  resolution  auto, 1440p, 2160p, 1080p or 720p.
  frame_rate  auto (60, or 30 with the deck row), 30, 40 or 60.
  input       auto (keyboard and mouse, and pads), pad or kbm.
              The default is pad on a Steam Deck.
  display     borderless or windowed.
  wayland     1 uses Wine's Wayland driver. It needs GE-Proton. Not on a
              Steam Deck.

In the game, F10 opens the Warp menu. It has more settings, for example
the upscaler (DLSS or FSR), frame generation and gamma. A choice that you
make in F10 is used before larp-options.ini. F9 shows the performance panel.


Where Warp keeps its files
--------------------------

Warp keeps larp's folder names, so saves and caches of larp stay usable.

  ~/.local/share/larp       the Proton prefix, saves, DLSS, FSR, SDL3 and
                            play.log (the log of the last start)
  ~/.cache/larp             shader and pipeline caches
  ~/.config/larp/linux.env  optional settings for the launcher. See
                            linux/config.example.env.

The first start translates and compiles the game's shaders. It takes much
longer than later starts. Do not delete ~/.cache/larp, because the next
start then must do this work again. If you used upstream larp or an older
build before, the first start of this build also translates again
(Cache: FULL).


Ray traced shadows and reflections
----------------------------------

This package does not contain upstream larp's replacement shaders
(the shader-replace folder). They are made from the game's own shaders.
Without them, the game runs, but ray traced shadows, ray traced
reflections and some indirect light are missing. Warp writes one warning
about it at the start.

If you want them, the setup can download the folder from upstream larp's
own release and compare each file with a pinned hash:

     ./linux/setup.sh --with-shader-replace

Upstream reports that these shaders can make the rare "device lost" hang
more likely on NVIDIA cards (https://github.com/larpcity/larp/pull/3813):
if you see it, leave them off.


Known problems
--------------

1. In rare cases, the graphics card stops with a "device lost" error (the
   log says "device removal"): the game freezes or goes black, then closes.
   Starting it again works. Please report it with play.log (see below).
2. After a long session, textures can stutter. This version reduces the
   problem more, but it is not yet proven over very long sessions.
   Restarting the game clears it.
3. The first start on a new Proton version rebuilds the pipeline cache,
   once per Proton version: in our test about 7.5 GB more disk and a longer
   hold at start-up.
4. If the game does not start, read ~/.local/share/larp/play.log. Attach
   that file when you report a problem.


Report a problem
----------------

Report problems with Warp at https://github.com/Lumice/larp-linux/issues
(not to upstream larp: upstream did not make this build). Attach
~/.local/share/larp/play.log, and say which graphics card, Linux
distribution (or Steam Deck) and Proton version you use.


Licence and credits
-------------------

Warp, larp and VIctory are free software under the GNU General Public
License, version 3 or later. See LICENSE. Warp is a fork of larp
(https://github.com/larpcity/larp), which is a fork of VIctory. The
launcher in linux/ is upstream larp's Linux launcher with changes for this
package. THIRD-PARTY.txt lists the other parts and where they come from.

Thanks to the larp and VIctory authors and contributors, and to everyone
who made Proton, Wine, vkd3d-proton and DXVK.
