# Slicer

Sailhand works with the files you already have. Three settings in the slicer let it show and offer more.

## Layers

Klipper knows the layers only when the slicer reports them. Then the print page shows the current layer and the
number of layers, and the [layer pause](macros.md#pause-at-a-layer) is available. Without them the number of layers is an
estimate (marked `~`) and there is no current layer.

In PrusaSlicer, SuperSlicer and OrcaSlicer (Printer settings → Custom G-code), add as first line of Start G-code:

```text
SET_PRINT_STATS_INFO TOTAL_LAYER=[total_layer_count]
```

and to After layer change G-code:

```text
SET_PRINT_STATS_INFO CURRENT_LAYER={layer_num + 1}
```

For other slicers see the documentation of [Mainsail](https://docs.mainsail.xyz/slicers/prusaslicer/) or
[KlipperScreen](https://klipperscreen.readthedocs.io/en/latest/Quicktips/).

## Exclude objects

Add to `printer.cfg`:

```ini
[exclude_object]
```

Then either turn on the slicer's option to label objects for Klipper (it writes `EXCLUDE_OBJECT_DEFINE`), or let
Moonraker label them in `moonraker.conf`:

```ini
[file_manager]
enable_object_processing: True
```

When the file defines the outlines of the objects, the Objects dialog draws them on a map of the bed; otherwise it
lists them by name.

![Exclude objects on the bed map](screenshots/objects-map.png)

## Thumbnails

The file list and the print page show the slicer's thumbnail until Sailhand has drawn its own
[picture](features.md#print) of the file, or always when that is switched off. Sailhand takes the sharpest thumbnail
of the file, so a small one and a square one are enough. In PrusaSlicer or OrcaSlicer:

```text
32x32/PNG, 300x300/PNG
```
