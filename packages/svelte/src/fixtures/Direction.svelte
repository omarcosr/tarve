<script>
  export function pageDirection(dir) { document.documentElement.setAttribute("dir", dir); }
</script>

<div id="page"><div id="plain"></div></div>
<div id="attr" dir="rtl"><div id="attrChild"></div></div>
<div id="styled" class="styled"><div id="styledChild" class="start"></div></div>
<div id="upper" class="upper"><div id="inherits" class="inherits"></div></div>
<div id="ordered"><div id="later" class="later"></div><div id="earlier" class="earlier"></div></div>

<style>
  .styled { direction: rtl; }
  .start { margin-inline-start: 8px; padding-inline-end: 4px; }
  .upper { direction: RTL; }
  .inherits { direction: ltr; direction: inherit; }
  .later { padding-inline-start: 16px; padding-left: 8px; }
  .earlier { padding-left: 8px; padding-inline-start: 16px; }
</style>
