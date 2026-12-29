# Wide conversation

As a user, I want to widen the conversation to the full window with one click, so that long prompts
and answers use the empty side space.

## UC-wide-chat-1: widen and narrow

- Actor: the person, on a desktop window (768 px or wider).
- Trigger: a click on the left or right edge of the conversation (a chevron shows on hover).
- Main scenario:
  1. The messages, the box and the lines above it grow from 760 px to the full width of the
     conversation column, and the side margins of the chat view go too, so the panels reach the
     left and right edges of the window.
  2. The edges now point inward; a click on either one narrows it back.
  3. The choice is saved with the other display settings and survives a reload or relaunch.
- Alternative: on the phone the edges are not shown; the conversation already fills the screen.
- Result: the same width in every topic until the person clicks again.

## UC-window-1: a screen smaller than the window

- On Windows the desktop app opens at 1440x900, wholly within the monitor's work area (the screen
  less its bars): moved into it when the system places it over an edge, and shrunk when the area is
  smaller. On Linux the desktop places and fits it.
