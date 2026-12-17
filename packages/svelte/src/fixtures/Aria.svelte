<script lang="ts">
  let expanded = $state(false);
  let actions: string[] = $state([]);
  const bars = [{ id: "bar-1", role: "button", label: "January", x: 0, y: 0, width: 20, height: 80, actions: ["click"] }];
  export function toggle() { expanded = !expanded; }
  export function heard() { return actions; }
</script>

<header id="top"><nav id="links" aria-label="Main"><button id="menu" aria-expanded={expanded} aria-controls="list">Menu</button></nav></header>
<main id="content">
  <article id="post"><header id="post-head">Post</header></article>
  <section id="named" aria-label="Comments">x</section>
  <section id="plain">y</section>
  <div id="status" role="status" aria-live="polite" aria-atomic="true">Saved</div>
  <canvas id="chart" width="100" height="100" accessibleNodes={bars} onaccessibleaction={(event: CustomEvent) => actions.push(`${event.detail.node} ${event.detail.action}`)}></canvas>
</main>
<footer id="foot">Footer</footer>
