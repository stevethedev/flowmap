---
"flowmap": minor
---

Group folders by what they do, not only by where they sit. In `.flowmap/groups.toml`, name some of a folder's children as one
box (`[[group]]` with `name`, `parent`, `members` patterns such as `flowmap-lang-*`, and an optional `note`). A group opens and
closes like a folder, its lines and annotations are worked out from the code the same way, and it is drawn with a dashed border
so it is clear a person named it, not the code. New files that match its patterns join it on their own. Diagnostics lists a group
whose patterns no longer match anything, whose parent is gone, or whose children are all in an earlier group; nothing is changed
for you. The CLI takes the same file with `flowmap analyze … --groups <file>`.
