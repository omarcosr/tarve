export { createDocuments, FileChangedError } from "./documents";
export type {
  AttachOptions, AutosaveMode, AutosaveOptions, CloseAnswer, CloseOptions, CloseReason, Document, DocumentCommands,
  DocumentFormat, Documents, DocumentsApp, DocumentsOptions, DocumentWindowOptions, EditOptions, ErrorContext,
  FileChangedAnswer, FileMenuOptions, MenuBarLayout, RecoveredDocument,
} from "./documents";
export type { ChangeKind } from "./history";
export type { Clock } from "./autosave";
export { defaultLabels, fileMenuAccelerators } from "./menu";
export type { DocumentAction, DocumentLabels, FileMenuAccelerators } from "./menu";
export { writeAtomic } from "./files";
