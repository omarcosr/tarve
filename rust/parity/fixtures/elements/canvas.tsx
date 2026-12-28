import { Path2D } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("canvas", {
  base: () => <canvas />,
  scenarios: {
    // go/parity/fixtures.tsx canvas, without object-literal arguments (no mechanical Rust form).
    paint: () => (
      <canvas id="paint" width={64} height={32} ariaLabel="Chart" aria-describedby="d" style={{ width: 128 }} onDraw={ctx => {
        ctx.fillStyle = "#ff0000";
        ctx.fillRect(2, 2, 10, 10);
        ctx.strokeStyle = "rgba(0, 0, 255, 0.5)";
        ctx.lineWidth = 3;
        ctx.setLineDash([4, 2, 1]);
        ctx.beginPath();
        ctx.moveTo(1, 1);
        ctx.quadraticCurveTo(10, 30, 20, 4);
        ctx.bezierCurveTo(30, 0, 40, 30, 50, 10);
        ctx.arc(40, 16, 6, 0, Math.PI * 1.5, true);
        ctx.closePath();
        ctx.stroke();
        const gradient = ctx.createLinearGradient(0, 0, 64, 0);
        gradient.addColorStop(1, "white");
        gradient.addColorStop(0, "#00ff0080");
        ctx.fillStyle = gradient;
        ctx.save();
        ctx.translate(5, 5);
        ctx.rotate(0.5);
        ctx.globalAlpha = 0.5;
        ctx.globalCompositeOperation = "multiply";
        ctx.shadowColor = "black";
        ctx.shadowBlur = 4;
        ctx.filter = "blur(2px) drop-shadow(1px 2px 3px red) opacity(50%)";
        ctx.roundRect(0, 0, 20, 10, 4);
        ctx.fill("evenodd");
        ctx.restore();
        ctx.rect(30, 2, 8, 8);
        ctx.clip();
        ctx.font = "italic bold 12px Georgia, serif";
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.letterSpacing = "2px";
        ctx.direction = "rtl";
        ctx.fillText("Hi\tthere", 32, 16, 40);
        ctx.clearRect(60, 0, 2, 2);
        ctx.fill(new Path2D("M0 0 h10 v10 Z m20 20 a5 5 0 1 1 10 0"));
        ctx.drawImage("https://example.com/a.png", 1, 2, 3, 4);
      }} />
    ),
    paint2: () => (
      <canvas id="paint2" width={48} height={24} onDraw={ctx => {
        ctx.reset();
        ctx.lineCap = "round";
        ctx.lineJoin = "bevel";
        ctx.miterLimit = 4;
        ctx.lineDashOffset = 1.5;
        ctx.setLineDash([3, 1]);
        ctx.shadowOffsetX = 2;
        ctx.shadowOffsetY = -1;
        ctx.shadowColor = "#00000080";
        ctx.imageSmoothingEnabled = false;
        ctx.imageSmoothingQuality = "high";
        ctx.setTransform(2, 0, 0, 2, 1, 1);
        ctx.transform(1, 0.5, 0, 1, 0, 0);
        const radial = ctx.createRadialGradient(10, 10, 1, 12, 12, 8);
        radial.addColorStop(0, "red");
        radial.addColorStop(1, "blue");
        ctx.strokeStyle = radial;
        ctx.strokeRect(1, 1, 8, 6);
        ctx.resetTransform();
        ctx.beginPath();
        ctx.moveTo(2, 2);
        ctx.arcTo(20, 2, 20, 20, 5);
        ctx.ellipse(30, 12, 6, 3, 0.3, 0, Math.PI, false);
        ctx.stroke();
        const conic = ctx.createConicGradient(0.5, 24, 12);
        conic.addColorStop(0, "yellow");
        conic.addColorStop(1, "green");
        ctx.fillStyle = conic;
        const shape = new Path2D();
        shape.rect(0, 0, 4, 4);
        ctx.fill(shape);
        ctx.clip(shape, "evenodd");
        ctx.font = "16px serif";
        ctx.wordSpacing = "3px";
        ctx.fontKerning = "none";
        ctx.fontStretch = "condensed";
        ctx.fontVariantCaps = "small-caps";
        ctx.textRendering = "geometricPrecision";
        ctx.strokeText("a b", 4, 20);
      }} />
    ),
    empty: () => <canvas />,
  },
});
