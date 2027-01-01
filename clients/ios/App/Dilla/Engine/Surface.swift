import PhoneClient

// The surface the session is written against, by names that do not meet the generated module's: PhoneEngine.swift imports
// that module alone, and sees these. This file imports PhoneClient alone, so each bare name here is its own.
typealias Surface = Engine
typealias SurfaceFlow = SignInFlow
typealias SurfaceClient = PhoneClient
typealias SurfaceVoice = VoiceCalls
typealias SurfaceKeys = KeyStore
typealias SurfaceError = EngineError
typealias SurfaceInstance = InstanceRow
typealias SurfaceOwed = Owed
typealias SurfaceEnrolled = Enrolled
typealias SurfaceStatus = StatusView
typealias SurfaceHome = HomeView
typealias SurfaceServer = ServerView
typealias SurfaceChannel = ChannelView
typealias SurfaceBadge = Badge
typealias SurfaceDms = DmsView
typealias SurfaceDmRow = DmRowView
typealias SurfaceLine = LastLine
typealias SurfacePerson = PersonView
typealias SurfaceConversation = ConversationView
typealias SurfaceRow = RowView
typealias SurfaceMessage = MessageView
typealias SurfaceReply = ReplyView
typealias SurfaceReaction = ReactionView
typealias SurfacePhase = Phase
typealias SurfaceConnection = Connection
typealias SurfaceChannelKind = ChannelKind
typealias SurfaceLineKind = LineKind
typealias SurfacePageState = PageState
typealias SurfaceEarlier = Earlier
typealias SurfaceDay = DayHint
typealias SurfaceFailReason = FailReason
typealias SurfaceBlock = Block
typealias SurfaceRun = Run
typealias SurfaceRestore = RestoreView
typealias SurfaceRestorePhase = RestorePhase
typealias SurfaceMessageState = MessageState
typealias SurfaceReplyState = ReplyState
typealias SurfaceOrigin = Origin
