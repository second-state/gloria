// The worker of offscreen.html. It draws three frames on the canvas of the page, one in each timer task, and it
// gives the page a bitmap of the left half of the last frame.
let g = null;
let frames = 0;

function frame() {
  frames += 1;
  // A blue field with one more orange bar in each frame.
  g.fillStyle = '#1565c0';
  g.fillRect(0, 0, 120, 80);
  g.fillStyle = '#ef6c00';
  for (let i = 0; i < frames; i++) g.fillRect(10 + i * 40, 20, 20, 40);
  if (frames < 3) {
    setTimeout(frame, 10);
    return;
  }
  createImageBitmap(g.canvas, 0, 0, 60, 80, { resizeWidth: 120, resizeHeight: 80, resizeQuality: 'pixelated' }).then((bitmap) => {
    postMessage({ bitmap, frames }, [bitmap]);
  });
}

onmessage = (e) => {
  g = e.data.canvas.getContext('2d');
  frame();
};
