---
"tao": patch
---

On Linux, `WindowEvent::ModifiersChanged` reports all the modifiers held down. Before, pressing a modifier reported that one alone, and releasing one reported none, so a shortcut such as Ctrl+Shift+K could not be matched.
