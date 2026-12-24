<script>
  let hot = $state(false), tint = $state("#111111");
  export function heat() { hot = true; }
  export function paint(color) { tint = color; }
</script>

<div id="parent" class="parent" class:hot>
  <div id="line" class="line">line</div>
  <div id="mark" class="mark">mark</div>
</div>
<div style:color={tint}><div id="inline" style="border: 1px solid currentColor">inline</div></div>
<div id="link" class="link">link</div>
<div id="lines" class="lines">box <em>run</em></div>
<div id="flexed" class="flexed"><span id="item" class="lines">item</span></div>
<div id="ruled" class="ruled"><div>child</div></div>
<div id="broken" class="broken">broken</div>

<style>
  .parent { color: #ff0000; }
  .hot { color: #0000ff; }
  .line { border: 1px solid currentColor; box-shadow: 0 1px 2px color-mix(in srgb, currentColor 50%, transparent); }
  .link { color: #808080; border: 1px solid currentColor; }
  .link:hover { color: #ff0000; }
  .lines { text-decoration: underline line-through; }
  .ruled::before { content: "~"; text-decoration: underline overline; }
  .flexed { display: flex; }
  .mark { color: #00ff00; }
  .mark::before { content: "*"; color: #123456; background: currentColor; }
  .broken { background: #101010; background: unknown(1); color: nonsense; text-align: middle; filter: none none; border: 1px solid nothing; }
</style>
