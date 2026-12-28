# Global tracks

`G` shows them over the tracks area: Arrangement, Markers, Tempo, Signature and Key. Right-click a
row's name (or focus it and press Enter) to show or hide rows; drag a row's lower edge for its height
(`studio.global_row`). The chord row is not one of these.

| Row | By pointer | By key | Commands |
|---|---|---|---|
| Arrangement | **+** or double-click adds; drag moves the section and everything under it; Option-drag copies; drag an edge to resize; double-click renames; the menu duplicates or deletes, with or without the content | focus a section: Enter edits (name, first bar, bars), Delete removes it | `arrangement.add`, `.rename`, `.resize`, `.move`, `.delete`, `.list` |
| Markers | drag a flag to move, drag the handle at its end to resize, click to jump, double-click to name | Option-' new at the playhead, Option-, and Option-. previous and next | `markers.*`, `studio.new_marker` |
| Tempo | double-click (or Pencil click) adds a point; drag sideways for when, up and down for how fast; double-click a point to type; its menu makes a curve to the next point or removes it; the row's menu opens the Tempo List | focus a point: Enter | `event.tempo`, `event.tempo_move`, `event.tempo_remove`, `event.tempo_linear`, `event.tempo_s_curve`, `event.tempo_parabolic` |
| Signature, Key | double-click adds at that bar; double-click a flag edits it; its menu deletes it | focus the row or a flag: Enter | `event.meter`, `event.meter_remove`, `event.add_key_change`, `event.key_remove` |

Limits: a curve is a run of tempo steps, as the tempo map has no ramps. A section cannot be dropped
inside another one. Meter changes travel with a section only where it lands on a bar line.
