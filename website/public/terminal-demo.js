// Built from a terminal capture of the six commands the demo plays. Every line
// is what opal printed; the warnings after each result are left out, and the
// first install shows its resolving count and then its result, not the
// download in between.
window.OPAL_DEMO = {
 "install": {
  "header": "<span class=\"t-b\">opal install</span> <span class=\"t-d\">v0.6.0 (a69df71)</span>",
  "frames": [
   {
    "html": "<span class=\"t-sky\">⠹</span> <span class=\"t-b\">resolving</span>  <span class=\"t-d\">0s</span>",
    "ms": 240
   },
   {
    "html": "<span class=\"t-sky\">⠼</span> <span class=\"t-b\">resolving</span><span class=\"t-d\">  [15/368]</span>  <span class=\"t-d\">1s</span>",
    "ms": 240
   },
   {
    "html": "<span class=\"t-sky\">⠦</span> <span class=\"t-b\">resolving</span><span class=\"t-d\">  [40/407]</span>  <span class=\"t-d\">3s</span>",
    "ms": 240
   },
   {
    "html": "<span class=\"t-sky\">⠙</span> <span class=\"t-b\">resolving</span><span class=\"t-d\">  [206/428]</span>  <span class=\"t-d\">4s</span>",
    "ms": 240
   },
   {
    "html": "<span class=\"t-sky\">⠦</span> <span class=\"t-b\">resolving</span><span class=\"t-d\">  [417/433]</span>  <span class=\"t-d\">5s</span>",
    "ms": 240
   }
  ],
  "result": [
   "<span class=\"t-g\">+</span> <span class=\"t-b\">next</span><span class=\"t-d\">@16.3.2</span>",
   "<span class=\"t-g\">+</span> <span class=\"t-b\">react</span><span class=\"t-d\">@19.2.8</span>",
   "<span class=\"t-g\">+</span> <span class=\"t-b\">react-dom</span><span class=\"t-d\">@19.2.8</span>",
   "<span class=\"t-g\">+</span> <span class=\"t-b\">@tailwindcss/postcss</span><span class=\"t-d\">@4.3.5</span>",
   "<span class=\"t-g\">+</span> <span class=\"t-b\">@types/node</span><span class=\"t-d\">@20.19.43</span> <span class=\"t-d\">(+ 6 more)</span>",
   "<span class=\"t-g\">367</span> packages installed <span class=\"t-d\">[</span><span class=\"t-b\">9.4s</span><span class=\"t-d\">]</span>  <span class=\"t-d\">(resolve 5.3s, fetch 3.5s, link 420ms)</span>",
   "<span class=\"t-d\">skipped 70 optional packages built for other platforms</span>"
  ]
 },
 "again": [
  "<span class=\"t-b\">opal install</span> <span class=\"t-d\">v0.6.0 (a69df71)</span>",
  "<span class=\"t-g\">367</span> packages already installed <span class=\"t-d\">[</span><span class=\"t-b\">75ms</span><span class=\"t-d\">]</span>",
  "<span class=\"t-d\">skipped 70 optional packages built for other platforms</span>"
 ],
 "add": [
  "<span class=\"t-b\">opal add</span> <span class=\"t-d\">v0.6.0 (a69df71)</span>",
  "<span class=\"t-g\">+</span> <span class=\"t-b\">zustand</span><span class=\"t-d\">@5.1.1</span>",
  "<span class=\"t-g\">368</span> packages installed <span class=\"t-d\">[</span><span class=\"t-b\">327ms</span><span class=\"t-d\">]</span>  <span class=\"t-d\">(resolve 295ms, fetch 0ms, link 17ms)</span>",
  "<span class=\"t-d\">1 added, 367 already in place</span>",
  "<span class=\"t-d\">skipped 70 optional packages built for other platforms</span>"
 ],
 "frozen": [
  "<span class=\"t-b\">opal install</span> <span class=\"t-d\">v0.6.0 (a69df71)</span>",
  "<span class=\"t-g\">368</span> packages already installed <span class=\"t-d\">[</span><span class=\"t-b\">76ms</span><span class=\"t-d\">]</span>",
  "<span class=\"t-d\">skipped 70 optional packages built for other platforms</span>"
 ],
 "verify": [
  "18727 objects, 402.6 MiB",
  "temp files: 0",
  "all objects match their hash keys"
 ],
 "upgrade": [
  "opal 0.6.0 is already the latest release"
 ]
};
