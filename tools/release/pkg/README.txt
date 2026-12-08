larp-linux 1.2.3.1
==================

larp-linux runs the Xbox Series version of GTA VI on Linux through Proton.
You must own the game. This package contains no game files.

larp-linux is a build of larp (https://github.com/larpcity/larp) for
Proton on Linux. It adds fixes and defaults that were tested on Linux.
Source code: https://github.com/Lumice/larp-linux (GPL-3.0-or-later).


What is tested
--------------

Tested: one NVIDIA RTX 5070 with 12 GB of video memory, on Linux, with
GE-Proton. Nothing else is tested.

Not tested: AMD and Intel graphics cards on Linux, and the Steam Deck. They
can work, but nobody tried this package on them. Reports are welcome.

Windows: this package is for Linux only. On Windows, use upstream larp's own
release: https://github.com/larpcity/larp/releases
The release also has an experimental Windows zip of larp-linux. Nobody has
tested it on Windows; see its README-WINDOWS.txt.


What you need
-------------

1. The game folder. It contains game_scarlett_master.exe.
2. Steam with Proton Experimental, or GE-Proton 11-16 or newer.
3. winetricks, curl and unzip. Your package manager has them.
4. umu-launcher (recommended). Without it, larp-linux starts Proton's own
   script, which needs python3.


First start on a Linux desktop
------------------------------

1. Extract the zip to a folder of your choice.
2. Open a terminal in that folder.
3. Run the setup once:

     ./linux/setup.sh

   The setup makes a Proton prefix (a private Windows folder for the game)
   in ~/.local/share/larp. It installs Microsoft's d3dcompiler_47 with
   winetricks. It downloads DLSS (NVIDIA cards), FSR (other cards) and
   SDL3 (game pads) from their makers. It compares each download with the
   SHA-256 hash in THIRD-PARTY.txt and keeps only a file that matches. If a
   download fails, the game still starts without that part.

4. Start the game and give the game folder:

     ./play.sh /path/to/the/game/folder

   larp-linux saves the folder. Later, start the game with ./play.sh only.

To see what a start will use, without starting the game, run:

     ./play.sh --print-env


Steam and the Steam Deck
------------------------

The Steam Deck is not tested.

1. On the Deck, switch to Desktop Mode.
2. Do steps 1 to 4 of "First start on a Linux desktop" in Konsole.
3. In Steam, select "Add a Non-Steam Game" and select play.sh.
4. Do not set a compatibility tool on that shortcut. play.sh starts Proton
   itself.

On a Steam Deck, larp-linux uses the "deck" preset: Series S, 1280x720,
30 fps and pads only.


Options
-------

larp-options.ini (beside the bin folder) holds a short list of options.
Delete a line to get its default.

  preset      auto picks a row by the video memory of your card: 16gb, 12gb
              or 8gb, or deck on a Steam Deck. Only 12gb is tested.
  resolution  auto, 1440p, 2160p, 1080p or 720p.
  frame_rate  auto (60, or 30 on a Deck), 30, 40 or 60.
  input       auto (keyboard and mouse, and pads), pad or kbm.
              The default is pad on a Steam Deck.
  display     borderless or windowed.
  wayland     1 uses Wine's Wayland driver. It needs GE-Proton. Not on a
              Steam Deck.

In the game, F10 opens the larp menu. It has more settings, for example
the upscaler (DLSS or FSR), frame generation and gamma. A choice that you
make in F10 is used before larp-options.ini. F9 shows the performance panel.


Where larp-linux keeps its files
--------------------------------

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
reflections and some indirect light are missing. larp writes one warning
about it at the start.

If you want them, the setup can download the folder from upstream larp's
own release and compare each file with a pinned hash:

     ./linux/setup.sh --with-shader-replace


Known problems
--------------

1. In rare cases, the graphics card stops (a GPU hang). Then the game
   freezes or closes. Start it again.
2. After a long session, textures can stutter. This version reduces the
   problem more, but it is not yet proven over very long sessions.
   Restarting the game clears it.
3. If the game does not start, read ~/.local/share/larp/play.log. Attach
   that file when you report a problem.


Licence and credits
-------------------

larp-linux, larp and VIctory are free software under the GNU General Public
License, version 3 or later. See LICENSE. The launcher in linux/ is upstream
larp's Linux launcher with changes for this package. THIRD-PARTY.txt lists
the other parts and where they come from.

Thanks to the larp and VIctory authors and contributors, and to everyone
who made Proton, Wine, vkd3d-proton and DXVK.
