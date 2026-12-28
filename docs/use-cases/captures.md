# Captures: an agent shows the screen it changed

As a user, I want an agent that changed a screen to prove it with captures in the chat.

Turned on with `NIER_CAPTURE=on`; needs Linux with Docker (`services/capture/`, tool `capture`,
routes `GET` and `POST /internal/capture`).

- UC-captures-1 (cargo) With captures on, the agent has the tool `capture`; off, it is not listed, and
  Nier runs nothing for it.
- UC-captures-2 (cargo, Docker) A page of this computer, or an HTML file of the topic, is pictured in
  each size (desktop, phone, WIDTHxHEIGHT) and theme (light, dark) asked, after its steps (click,
  type, press, scroll, wait), whole window or one element with 16 px around.
- UC-captures-3 (cargo) The pictures are saved in `out/captures/` under names that never repeat; the
  answer gives the paths to name, the final address, the errors and failed requests of the page, and
  for "after" the latest "before" of the same name, size and theme.
- UC-captures-4 (cargo) Only this computer (localhost, *.localhost, 127.0.0.1, [::1], any port) is
  pictured or reached. Internet and local network pages, hidden files, links and files outside the
  topic are refused. What the page itself asks elsewhere (redirect, frame, image, fetch, socket,
  WebRTC) is refused inside the browser and named in the answer, and a page that ends elsewhere
  saves nothing.
- UC-captures-5 (cargo, Docker) The browser runs in a container made for the call and removed after
  it: no port opened by it, no folder of the computer in it, no profile, 1 GB and 45 s at most, two calls at
  once.
- UC-captures-6 (cargo) The image (Microsoft's Playwright, about 1 GB) is downloaded in the background
  when Nier starts with captures on and 4 GB are free, never during a call; turning them off removes
  it only if Nier downloaded it. On another system than Linux nothing is downloaded and the tool says so.
- Failure: nothing listening, Docker not answering, image still downloading, element absent or
  matching several, too long, out of memory: one sentence each, saying what to do. A step that cannot
  be done returns the page at that moment, not saved.
- Not covered: the picture shows the page in Chromium, not a desktop or phone app window, nor Safari
  or Firefox.
