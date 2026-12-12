---
default: patch
---

# Reconnecting to an install redraws the screen in batches

Zeatend limits the number of journal lines waiting for the screen and reads the remaining output a line at a time when the install ends.
