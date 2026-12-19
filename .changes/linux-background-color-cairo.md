---
tao: patch
---

On Linux, the background color of a transparent window is drawn with the right color. The red, green and blue channels were passed to cairo as 0–255 instead of 0.0–1.0, so any non-black color was drawn as white.
