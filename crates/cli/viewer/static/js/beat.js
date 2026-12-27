// A worker that only counts time: a browser slows the timers of a page that nobody sees down to one a minute, not these.
setInterval(() => postMessage(0), 3000);
