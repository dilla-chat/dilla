package chat.dilla.app

/** Whether Telecom's list of calls (`dumpsys telecom`) holds a self-managed one of [app]'s, in [state] where one is asked for. */
internal fun telecomHolds(dump: String, app: String, state: String?): Boolean = dump.lineSequence().any {
    it.trimStart().startsWith("[Call id=") && (state == null || "state=$state," in it) && "tpac=ComponentInfo{$app/" in it && "self_mng" in it
}
