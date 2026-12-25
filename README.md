# DUDX FPS

**DUDX FPS makes Wizard101 run smoothly.** It is a single file that you put into the game's folder.

![A crowd of players around the pond in the Commons](images/crowd.jpg)

## What you get

![Frames per second in a crowd. Normal Game: 55 on average. DUDX FPS: 190 on average](images/fps.svg)

- **More than three times the frames**.
- **Fewer stutters.** Even its slowest moments are faster than the game alone is on average.
- **The same picture.** No AI-Frames or Frame-Generation is used.

Measured on an **Intel i9-14900K** and a **GeForce RTX 5090**, with ~100 characters.

## Why the game is slow & how we fix it

Wizard101 does almost everything on a single core, while other cores and the GPU waits.

![The normal game creates one frame in the same amount of time, during which DUDX FPS makes more than three](images/cores.svg)

- **Multithreading.** DUDX FPS introduces multithreading, making better use of multiple cores.
- **Filling the gaps.** When the game is late, DUDX FPS renders an extra picture in which everything has moved on a little. This is not frame-generation. DUDX FPS is aware of the game-world and can simply render a half-updated world.

## Install it

1. Close the game.
2. Download [`d3d9.dll`](https://github.com/41Baloo/dudx-fps/releases/latest/download/d3d9.dll) and put it into the game's `Bin` folder, usually `C:\ProgramData\KingsIsle Entertainment\Wizard101\Bin`.
3. Start the game as always.

To remove it, close the game and delete that file.

If the game changes too much due to an update DUDX FPS switches itself off and will ask you to update it. Close the game and replace `d3d9.dll` with the latest download (or remove it for the time being).

## Linux, Steam Deck and Wine

Put the same `d3d9.dll` in the game's `Bin` folder.

- In **Steam (Proton)**, right-click Wizard101 and choose **Manage** --> **Browse local files** to find `Bin`.
  Under **Properties** --> **General** --> **Launch Options**, enter `WINEDLLOVERRIDES="d3d9=n,b" %command%`.
- If you used the game's launcher in **Wine**, look in your Wine folder under `drive_c/ProgramData/KingsIsle Entertainment/Wizard101/Bin`.
  Wine 11.7 and newer load the file automatically. On older versions, open `winecfg`, go to **Libraries** and add `d3d9` as **native, builtin**.

## While you play

![The overlay in its three sizes, and the letters DUDX FPS](images/overlay.jpg)

DUDX FPS comes with an overlay:

- **Drag** it to where you want it.
- **Click** it to change its size: small, medium or large.
- **F9** hides it and shows it again.
- **Right-click** it to limit FPS to your monitor's refresh rate and save power. Right-click again to turn the limit off.

The "DUDX FPS" watermark can be dragged and changed in size the same way.

## Disclaimer

- **You use it at your own risk.** It is a third-party program inside an online game, and it has nothing to do with
  KingsIsle Entertainment. 
- **It is free and open source** under the [GPL-3.0](LICENSE). You may use, change and share it, as long as you keep the
  credit and share your source code under the same licence. Copyright (C) 2026 DUDX.
