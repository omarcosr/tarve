import { Attachment, Column, Icon } from "@tarve/core";
import { fixture } from "../../lib/fixture";

export default fixture("Attachment", {
  base: () => <Attachment name="a.pdf" />,
  scenarios: {
    files: () => <Column><Attachment id="file" name="a.pdf" size="2 MB" status="uploading" progress={40} onRemove={() => {}} removeLabel="Remove" /><Attachment name="b.pdf" status="error" leading={<Icon name="folder" />} /></Column>,
  },
});
