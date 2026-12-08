EXPERIMENTAL AND UNTESTED: nobody has run this package on real Windows.

Warp 1.2.3.1 for Windows (experimental)
=======================================

Warp is a fork of larp (https://github.com/larpcity/larp), GPL-3.0-or-later.
It was made and tested for Linux with Proton. This zip puts the same
larp.exe in a Windows folder, with a small setup and a start script. We
cannot test it on Windows. It can fail to start, crash, or run worse than
upstream larp.

Upstream larp has Windows builds that its authors and users test on
Windows. If you want a build that is known to work on Windows, use
upstream's release: https://github.com/larpcity/larp/releases

You must own the game. This package contains no game files.
Source code: https://github.com/Lumice/larp-linux (GPL-3.0-or-later).


What is tested
--------------

Tested: Linux with an NVIDIA card and GE-Proton, on the system below.
Other NVIDIA cards with enough video memory should work on Linux.

Tested on (the Linux test system; Windows itself is untested):

  CPU:     AMD Ryzen 5 7600X (6 cores / 12 threads)
  GPU:     NVIDIA GeForce RTX 5070 12 GB (driver 620.70.06)
  RAM:     32 GB DDR5
  Proton:  GE-Proton11-17

Untested, may not run: AMD cards and the Steam Deck. The Steam Deck is
likely too weak for this game, even if it starts. Reports are welcome.

Experimental and untested: Windows, so this whole package.

Warp carries upstream's fixes for AMD cards, switched on for AMD cards
only: BVH builder fences, first-lane heap indices in pixel shaders,
size-query heap indices kept apart (amdxc64 crashes), killed pixels
leaving at the kill, coherent views, loop-exit and join-edge forms, and
pipelines that survive the driver's compiler crashes; AMD Anti-Lag 2 in
F10 (off by default, shown on AMD cards only); handhelds and APUs with
unified memory detected (fewer workers, smaller copy feeds; LARP_UMA and
LARP_UMA_SINGLE_COPY override); opt-in switches LARP_FSR_VERSION,
LARP_FSR_FG_VERSION, LARP_HOST_MAX_WAVE and LARP_EVEN_PACING. NVIDIA cards
run as before. We have not tested any of this on AMD hardware, so AMD
cards stay untested.


Report problems
---------------

Report problems with Warp's Windows package at
https://github.com/Lumice/larp-linux/issues
Do not report them to upstream larp: upstream did not make this build.
Say that you used the Windows package, and give your Windows version, your
graphics card and its driver version. Attach the zip that this command
makes (it removes your Windows user name from the logs):

     bin\larp.exe zip-logs


What you need
-------------

1. Windows 11 (64-bit) and a current graphics driver. Windows 10 is not
   expected to work (see "How this differs from Linux and from upstream").
2. The game folder. It contains game_scarlett_master.exe.
3. An internet connection for the setup's downloads.


First start
-----------

1. Extract the zip to a folder of your choice, for example
   D:\Games\Warp. Do not use a folder under "Program Files": Warp
   writes its cache, saves and logs into this folder.
2. Double-click setup.bat. Windows can show a warning for files from the
   internet. Select "More info" and "Run anyway" only if you trust this
   package.
3. Select the game folder in the window that opens.
   The setup saves it in game-dir.txt. It downloads DLSS (NVIDIA cards),
   FSR (other cards) and SDL3 from their makers. It compares
   each download with the SHA-256 hash in THIRD-PARTY.txt and keeps only a
   file that matches. If a download fails, the game still starts without
   that part.
4. Double-click play.bat to start the game.

The setup needs no administrator rights. It writes only into this folder
and reads the game folder. It changes nothing in Windows.

To see what is set up, without changing anything, run this in a command
prompt in this folder:

     setup.bat -Check

The first start translates and compiles the game's shaders. It takes much
longer than later starts. Do not delete the cache folder, because the next
start then must do this work again.


How this differs from Linux and from upstream
---------------------------------------------

- No Proton, no winetricks. Windows has its own d3dcompiler_47.dll.
- This larp.exe is built with MinGW for Proton. Upstream's Windows larp.exe
  is built with Microsoft's compiler and uses Microsoft's Agility SDK
  (the bin\D3D12 folder in upstream's zip). This larp.exe cannot use the
  Agility SDK. It uses the Direct3D 12 of Windows itself, which must
  support "enhanced barriers". That needs Windows 11 and a current driver.
  Without the Agility SDK, Warp makes some buffer views a slower and less
  tested way (upstream's LARP_AGILITY=0 mode). This can cost stability.
- Some settings are for Wine only. Warp turns them off by itself on
  Windows: the shader prewarm, the 8 ms pipeline wait, the drawn-pipeline
  limits and the sparse texture workaround.
- On Windows, keyboard and mouse and the PlayStation pad's own mode are on,
  as in upstream larp.
- Warp has defaults that upstream does not have (PC monitor gamma, the
  swap chain at the window's size, a bigger job pool, vehicle pool guards,
  the DLSS mask and colour clamp, a texture trim fix).
  They were tested only on Linux.
- This package has no launchers for each pad type, and no NVIDIA shader
  heap step (see below). larp-options.ini holds the options.


NVIDIA shader heap
------------------

Upstream larp tells NVIDIA users to set a bigger shader heap in the
driver once. Without it, the game can stop right after the loading screen
with 0x887A0005 (device removed). This changes a driver profile and needs
an administrator, so the setup does not do it. To see the current setting,
run in a command prompt in this folder (no administrator needed):

     bin\larp.exe nv-profile

To set it, run upstream's command in a PowerShell that you opened as
administrator (2048 for 12 GB cards and more, 1024 for 8 to 10 GB cards):

     & "D:\Games\Warp\bin\larp.exe" nv-profile --mb 2048

Use your own folder in that command. Do this only if you understand it.


Options
-------

larp-options.ini (in this folder) holds a short list of options. Delete a
line to get its default.

  preset      auto picks a row by the video memory of your card: 16gb, 12gb
              or 8gb. Only 12gb is tested (on Linux).
  resolution  auto, 1440p, 2160p, 1080p or 720p.
  frame_rate  auto (60), 30, 40 or 60.
  input       auto (keyboard and mouse, and pads), pad or kbm.
  display     borderless or windowed.

In the game, F10 opens the Warp menu. It has more settings, for example
the upscaler (DLSS or FSR), frame generation and gamma. A choice that you
make in F10 is used before larp-options.ini. F9 shows the performance panel.


Where the files are
-------------------

Everything is in this folder:

  bin\          larp.exe, and what the setup downloads: dlss\, fsr\, SDL3.dll
                (and shader-replace\ if you asked for it)
  cache\        shader and pipeline caches
  data\         saves and the game's settings
  logs\         play.log (the log of the last start) and play-previous.log
  game-dir.txt  the game folder that the setup saved


Ray traced shadows and reflections
----------------------------------

This package does not contain upstream larp's replacement shaders (the
shader-replace folder). They are made from the game's own shaders.
Without them, the game runs, but ray traced shadows, ray traced
reflections and some indirect light are missing.

If you want them, the setup can download the folder from upstream larp's
own release (about 134 MB) and compare each file with a pinned hash:

     setup.bat -WithShaderReplace

Upstream reports that these shaders can make the rare "device lost" hang
more likely on NVIDIA cards (https://github.com/larpcity/larp/pull/3813):
if you see it, leave them off.


Known problems
--------------

1. Not tested on Windows at all (see the top of this file).
2. It likely needs Windows 11: Windows 10 is not expected to work.
3. In rare cases, the graphics card stops with a "device lost" error (the
   log says "device removal"): the game freezes or goes black, then closes.
   Starting it again works. Please report it with the logs zip (see
   "Report problems" above).
4. After a long session, textures can stutter. Restarting the game clears
   it.


Licence and credits
-------------------

Warp, larp and VIctory are free software under the GNU General Public
License, version 3 or later. See LICENSE. Warp is a fork of larp
(https://github.com/larpcity/larp), which is a fork of VIctory.
THIRD-PARTY.txt lists the other parts and where they come from.

Thanks to the larp and VIctory authors and contributors.
