// The demo video on the start page plays by itself, muted and looping. Whoever asked the system
// for less motion gets it paused at the start, with the player's controls to play it.
(function () {
  "use strict";

  var video = document.getElementById("demo");
  if (!video || !window.matchMedia) return;
  var less = window.matchMedia("(prefers-reduced-motion: reduce)");

  function apply() {
    if (less.matches) {
      video.pause();
      video.currentTime = 0;
      video.controls = true;
    } else {
      video.controls = false;
      var p = video.play();
      if (p && p.catch) p.catch(function () { video.controls = true; });
    }
  }

  apply();
  if (less.addEventListener) less.addEventListener("change", apply);
})();
