# Design references (2026-11-27)

Screens were looked at on the web, and only patterns were taken: no logos, artwork or brand colours.

| Area | Reference | What we took |
|---|---|---|
| App sidebar | Linear sidebar ([changelog 2024-12-18](https://linear.app/changelog/2024-12-18-personalized-sidebar)) | 16 px icon before every item; items in named groups that fold open and closed (Linear: Personal / Workspace); the active item gets a filled, rounded background, not just bold text; counts sit right-aligned; the search field has a key hint. |
| Settings | Linear settings ([saasui.design/pattern/settings/linear](https://www.saasui.design/pattern/settings/linear)) | Settings get their own left menu, grouped with a heading for each group, instead of one long row of tabs; one centred content column (~760 px); every page starts with a title and a one-line description. |
| Brain controls | Obsidian graph view ([help: Graph view](https://obsidian.md/help/plugins/graph)) | The settings panel opens from a gear in the top-right corner. It has sections that fold (Obsidian: Filters / Groups / Display / Forces), and a "Restore defaults" in the panel header. |
| Brain look | Stellar Graph 3D ([plugin page](https://community.obsidian.md/plugins/stellar-graph)) | Each cluster sits in a soft coloured glow (a "nebula") in its group colour, so the groups read at a glance. |
| Brain labels | 3D Filamental Graph ([plugin page](https://community.obsidian.md/plugins/filamental)) | Group labels are small dark chips with a colour dot instead of bare text, so they stay readable over bright points. |
| Brain modes | Obsidian / Linear view switchers | Views become one segmented control that never wraps or overlaps the search box. |

## What changed in Mindcorpus
- `app/src/App.tsx`: grouped sidebar with icons, folding groups, filled active state, inbox count.
- `app/src/pages/SettingsPage.tsx`: grouped left menu, page title + description, centred column.
- `app/src/pages/BrainPage.tsx`: segmented view switcher, search with an icon, gear button, folding panel sections, restore defaults, glow toggle, legend card.
- `app/src/components/Brain3D.tsx`: group glows (nebulae), chip labels.
