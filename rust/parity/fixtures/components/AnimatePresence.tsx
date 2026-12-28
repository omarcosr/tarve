import { AnimatePresence, View } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("AnimatePresence", {
  base: () => <AnimatePresence id="a" present exit={{ opacity: 0 }}><View style={{ opacity: 1 }} /></AnimatePresence>,
  scenarios: {
    fade: () => <AnimatePresence id="fade" present enter={{ opacity: 0 }} exit={{ opacity: 0 }} transition={{ opacity: { duration: 200 } }}><View id="fading" style={{ opacity: 1 }} /></AnimatePresence>,
    leaving: () => <AnimatePresence id="gone" present={false} exit={{ opacity: 0, height: 0 }}><View id="leaving" /></AnimatePresence>,
  },
});
