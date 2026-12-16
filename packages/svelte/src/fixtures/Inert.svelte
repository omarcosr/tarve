<script lang="ts">
  let locked = $state(true);
  export function setLocked(value: boolean) { locked = value; }
</script>

<div id="static" inert><button>A</button></div>
<div id="bound" inert={locked}><button>B</button></div>
