// Built from a terminal capture of the six commands the demo plays. Every line
// is what opal printed; the warnings after each result are left out, and the
// first install shows its resolving count and then its result, not the
// download in between.
window.OPAL_DEMO = {
 "install": {
  "header": "<span class=\"t-b\">opal install</span> <span class=\"t-d\">v0.5.0 (8399ab8)</span>",
  "frames": [
   {
    "html": "<span class=\"t-sky\">⠴</span> <span class=\"t-b\">resolving</span>  <span class=\"t-d\">1s</span>",
    "ms": 240
   },
   {
    "html": "<span class=\"t-sky\">⠹</span> <span class=\"t-b\">resolving</span><span class=\"t-d\">  [11/11]</span>  <span class=\"t-d\">4s</span>",
    "ms": 240
   },
   {
    "html": "<span class=\"t-sky\">⠋</span> <span class=\"t-b\">resolving</span><span class=\"t-d\">  [76/76]</span>  <span class=\"t-d\">6s</span>",
    "ms": 240
   },
   {
    "html": "<span class=\"t-sky\">⠇</span> <span class=\"t-b\">resolving</span><span class=\"t-d\">  [210/210]</span>  <span class=\"t-d\">7s</span>",
    "ms": 240
   },
   {
    "html": "<span class=\"t-sky\">⠋</span> <span class=\"t-b\">resolving</span><span class=\"t-d\">  [424/428]</span>  <span class=\"t-d\">8s</span>",
    "ms": 240
   }
  ],
  "result": [
   "<span class=\"t-g\">+</span> <span class=\"t-b\">next</span><span class=\"t-d\">@16.3.2</span>",
   "<span class=\"t-g\">+</span> <span class=\"t-b\">react</span><span class=\"t-d\">@19.2.8</span>",
   "<span class=\"t-g\">+</span> <span class=\"t-b\">react-dom</span><span class=\"t-d\">@19.2.8</span>",
   "<span class=\"t-g\">+</span> <span class=\"t-b\">@tailwindcss/postcss</span><span class=\"t-d\">@4.3.5</span>",
   "<span class=\"t-g\">+</span> <span class=\"t-b\">@types/node</span><span class=\"t-d\">@20.19.43</span> <span class=\"t-d\">(+ 6 more)</span>",
   "<span class=\"t-g\">373</span> packages installed <span class=\"t-d\">[</span><span class=\"t-b\">32.4s</span><span class=\"t-d\">]</span>  <span class=\"t-d\">(resolve 8.8s, fetch 22.7s, link 833ms)</span>",
   "<span class=\"t-d\">skipped 64 optional packages built for other platforms</span>"
  ]
 },
 "again": [
  "<span class=\"t-b\">opal install</span> <span class=\"t-d\">v0.5.0 (8399ab8)</span>",
  "<span class=\"t-g\">373</span> packages already installed <span class=\"t-d\">[</span><span class=\"t-b\">523ms</span><span class=\"t-d\">]</span>",
  "<span class=\"t-d\">skipped 64 optional packages built for other platforms</span>"
 ],
 "add": [
  "<span class=\"t-b\">opal add</span> <span class=\"t-d\">v0.5.0 (8399ab8)</span>",
  "<span class=\"t-g\">+</span> <span class=\"t-b\">zustand</span><span class=\"t-d\">@5.1.1</span>",
  "<span class=\"t-g\">374</span> packages installed <span class=\"t-d\">[</span><span class=\"t-b\">577ms</span><span class=\"t-d\">]</span>  <span class=\"t-d\">(resolve 453ms, fetch 75ms, link 26ms)</span>",
  "<span class=\"t-d\">1 added, 373 already in place</span>",
  "<span class=\"t-d\">skipped 64 optional packages built for other platforms</span>"
 ],
 "frozen": [
  "<span class=\"t-b\">opal install</span> <span class=\"t-d\">v0.5.0 (8399ab8)</span>",
  "<span class=\"t-g\">374</span> packages already installed <span class=\"t-d\">[</span><span class=\"t-b\">464ms</span><span class=\"t-d\">]</span>",
  "<span class=\"t-d\">skipped 64 optional packages built for other platforms</span>"
 ],
 "verify": [
  "18752 objects, 525.2 MiB",
  "temp files: 0",
  "all objects match their hash keys"
 ],
 "upgrade": [
  "opal 0.5.0 is already the latest release"
 ]
};
