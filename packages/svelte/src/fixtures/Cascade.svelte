<script>
  let big = $state(false), size = $state("10px"), important = $state("1px");
  export function grow() { big = true; }
  export function set(value) { size = value; }
  export function pad(value) { important = value; }
</script>

<div id="outer" class="outer" class:big>
  <section><div id="deep" class="deep">deep</div></section>
</div>
<div style:font-size={size}><p><b>x</b></p><div id="inline" class="deep">inline</div></div>
<div id="card" class="card" style:padding={important}>card <div id="title" class="title">title</div></div>

<style>
  .outer { font-size: 20px; &.big { font-size: 2em; } }
  .deep { padding: 1em; }
  .card { padding: 9px !important; .title { opacity: 0.5; } }
  @media print, (width > 100px) { .title { gap: 3px; } }
</style>
