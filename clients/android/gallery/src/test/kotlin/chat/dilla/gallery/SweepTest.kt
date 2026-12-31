package chat.dilla.gallery

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.GraphicsMode

/**
 * Every family with fixtures passes this without a new test. SweepCheckTest shows that each check can fail.
 * `sgradle :gallery:testDebugUnitTest --tests '*SweepTest' -Pfamily=join` sweeps one family alone.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class SweepTest {
    @Test fun everyIdOfTheFamilyOpens() {
        for (family in families) assertEquals(family.id, Catalogue.of(family).map { it.id }.sorted(), (family.built.fixtures.map { it.id } + family.built.later).sorted())
        none(found.filter { it.check == null }.map { it.text } + families.flatMap { family -> likeness.problems(family.built.fixtures.map { it.id }, SHOW_THE_SAME) })
    }

    @Test fun whatFloatsIsOnTheList() = none(floats.problems(FLOATS.filter { id -> families.any { family -> family.built.fixtures.any { it.id == id } } }.toSet()))

    @Test fun whatDoesNotGrowIsOnTheList() = none(families.flatMap { family -> fixed.problems(family.built.fixtures.map { it.id }, DO_NOT_GROW) })

    @Test fun noTextIsCutAtTheLargestSize() = none(noTextIsCut, everyTextHasAStyle, everyTextIsSeen)

    @Test fun everyTargetIsLargeEnough() = none(everyTargetIsLarge)

    @Test fun everyControlHasAName() = none(everyControlIsNamed)

    @Test fun everyStopHasAsManyActionsAsAndroidTakes() = none(noStopHasTooManyActions)

    @Test fun nothingLeavesTheSmallPhone() = none(nothingLeavesTheSides, nothingStandsInTheBars)

    @Test fun itIsReadInTheOrderOfTheList() = none(found.filter { it.check == order && (FITS_NOW + SCROLLS_NOW).keys.none { place -> it.text.startsWith(place) } }.map { it.text })

    @Test fun whatIsHeldAsideIsAside() = assertEquals(heldAside, heldAside.filter { page -> found.any { it.check == nothingLeavesTheSides && it.text.startsWith("$page,") } }.toSet())

    /** Those of the families that are swept. */
    private val heldAside = HELD_ASIDE.filter { page -> families.any { family -> family.built.fixtures.any { it.id == page } } }.toSet()

    private fun none(vararg checks: Check) = none(found.filterNot { found -> found.check in BY_PLACE && HELD_ASIDE.any { found.text.startsWith("$it,") } }.filter { it.check in checks }.map { it.text })
    private fun none(found: List<String>) = assertEquals("${found.size} findings", "", found.joinToString("\n"))

    private companion object {
        /** Ids of a family that show the same on purpose, the first of them first, each with the reason. */
        val SHOW_THE_SAME: Map<Pair<String, String>, String> = mapOf(
            ("Channel:call=none" to "Channel:messageType=mono") to "the letters that all have one width are the only ones we have",
            ("R5-C-markdown-l" to "R5-C-markdown-xs") to "round 5 draws one page at two text sizes: the sweep's looks hold the sizes",
            ("DMs" to "R5-2-dm-list-dark-l") to "round 5 draws the list of DMs again at its sizes and looks: the sweep's looks hold them",
            ("DMs" to "R5-2-dm-list-dark-xs") to "round 5 draws the list of DMs again at its sizes and looks: the sweep's looks hold them",
            ("DMs" to "R5-2-dm-list-dark-xxxl") to "round 5 draws the list of DMs again at its sizes and looks: the sweep's looks hold them",
            ("DMs" to "R5-2-dm-list-hc-l") to "round 5 draws the list of DMs again at its sizes and looks: the sweep's looks hold them",
            ("R5-A-own-messages-l" to "R5-A-own-messages-xs") to "round 5 draws one page at two text sizes: the sweep's looks hold the sizes",
            ("R5-A-own-messages-l" to "R5-A-own-messages-no-colour") to "round 5 draws it again without colour: the sweep's looks hold that",
            ("R5-B-top-of-a-conversation-l" to "R5-B-top-of-a-conversation-xs") to "round 5 draws one page at two text sizes: the sweep's looks hold the sizes",
            ("R5-1-conversation-dark-l" to "R5-1-conversation-dark-xs") to "round 5 draws who wrote what at three text sizes and with more contrast: the sweep's looks hold them",
            ("R5-1-conversation-dark-l" to "R5-1-conversation-dark-xxxl") to "round 5 draws who wrote what at three text sizes and with more contrast: the sweep's looks hold them",
            ("R5-1-conversation-dark-l" to "R5-1-conversation-hc-l") to "round 5 draws who wrote what at three text sizes and with more contrast: the sweep's looks hold them",
            ("R5-1-conversation-dark-l" to "R5-1-conversation-hc-xs") to "round 5 draws who wrote what at three text sizes and with more contrast: the sweep's looks hold them",
            ("R5-1-conversation-dark-l" to "R5-1-conversation-hc-xxxl") to "round 5 draws who wrote what at three text sizes and with more contrast: the sweep's looks hold them",
            ("DM:start=actions" to "D-4.3") to "one board stands on the other",
            ("Call:start=live" to "410-1.3") to "the board of the largest text draws the call as it starts",
            ("You" to "410-2.1") to "the board of the largest text draws You as it is",
            ("Call:start=ringing" to "Calling") to "two boards draw the same state", ("Call:start=ringing" to "K-3.1") to "two boards draw the same state",
            ("Call:start=ended" to "K-4.1") to "two boards draw the same state", ("Call:start=noanswer" to "K-3.2") to "two boards draw the same state",
            ("Call:start=notrung" to "K-3.3") to "two boards draw the same state",
            ("41-1.2" to "D-1.2") to "two boards draw the same state",
            ("D-4.1" to "Open2-1.9") to "the later board draws the same sheet as high as its content",
            ("D-5.3" to "Open2-1.2") to "the later board says how Report looks, and the first has it already",
            ("414-1.1" to "414-1.2") to "the look of the phone is the other, not what is said",
            ("AN1-1.2" to "AN1-1.3") to "how the page goes back is the system's to draw",
            ("VoiceRoom:people=4" to "VoiceRoom:stage=none") to "one board stands on the other",
            ("VoiceRoom:people=4" to "VoiceRoom:selfcam=off") to "the first version sends no camera of its own",
            ("VoiceRoom:banner=started" to "RoomStarted") to "one board stands on the other",
            ("VoiceRoom:banner=data" to "RoomData") to "one board stands on the other",
            ("RoomWatch" to "VoiceRoom:stage=share") to "one board stands on the other",
            ("RoomWatch" to "VoiceRoom:pic=ok") to "one board stands on the other",
            ("VoiceRoom:stage=two" to "RoomTwo") to "one board stands on the other",
            ("VoiceRoom:stage=sharecam" to "RoomShareCam") to "one board stands on the other",
            ("VoiceRoom:stage=cam" to "RoomCam") to "one board stands on the other",
            ("VoiceRoom:stage=cam" to "VoiceRoom:pic=upright") to "an upright camera is drawn across the stage as every camera is; on the design list",
            ("VoiceRoom:stage=cam" to "L-2.1") to "an upright camera is drawn across the stage as every camera is; on the design list",
            ("VoiceRoom:pic=starting" to "L-1.1") to "one board stands on the other",
            ("VoiceRoom:pic=nosound" to "L-1.2") to "one board stands on the other",
            ("RoomWide:zoom=1" to "RoomWide:chat=off") to "the chat beside the picture is later, and the other boards draw what this one has as well",
            ("RoomWide:zoom=1" to "RoomWide:controls=on") to "the chat beside the picture is later, and the other boards draw what this one has as well",
            ("RoomWide:zoom=1" to "RoomWide:mic=on") to "the chat beside the picture is later, and the other boards draw what this one has as well",
            ("RoomWide:controls=off" to "RoomWideZoom") to "the second is drawn twice as large, and with the controls hidden nothing more is read",
            ("VoiceRoom:banner=moved" to "RoomMoved") to "one board stands on the other",
            ("VoiceRoom:banner=ended" to "RoomEnded") to "one board stands on the other",
            ("VoiceRoom:banner=modmuted" to "J-3.1") to "one board stands on the other",
            ("VoiceRoom:banner=nomic" to "J-3.2") to "one board stands on the other",
            ("VoiceRoom:banner=paused" to "J-3.3") to "one board stands on the other",
            ("VoiceRoom:banner=unchecked" to "J-4.1") to "one board stands on the other",
            ("VoiceRoom:banner=phonecall" to "J-4.2") to "one board stands on the other",
            ("J-4.3" to "VoiceRoom:ended=lost") to "one board stands on the other",
            ("J-5.1" to "VoiceRoom:ended=closed") to "one board stands on the other",
            ("J-5.2" to "VoiceRoom:ended=takenover") to "one board stands on the other",
            ("J-5.3" to "VoiceRoom:ended=disconnected") to "one board stands on the other",
            ("VoiceRoom:people=4" to "VoiceRoom:banner=none") to "one board stands on the other",
            ("VoiceRoom:people=4" to "VoiceRoom:ended=none") to "one board stands on the other",
            ("VoiceRoom:people=1" to "Room1") to "one board stands on the other",
            ("VoiceRoom:people=2" to "Room2") to "one board stands on the other",
            ("VoiceRoom:people=4" to "VoiceRoom:sheet=none") to "one board stands on the other",
            ("VoiceRoom:people=5" to "Room5") to "one board stands on the other",
            ("VoiceRoom:people=5" to "RoomV1") to "one board stands on the other, and the first version has none of the tools marked later",
            ("VoiceRoom:people=5" to "VoiceRoom:tools=none") to "one board stands on the other, and the first version has none of the tools marked later",
            ("VoiceRoom:people=14" to "Room14") to "one board stands on the other",
            ("VoiceRoom:sheet=output" to "RoomOutput") to "one board stands on the other",
            ("VoiceRoom:sheet=person" to "RoomPerson") to "one board stands on the other",
            ("ChannelReport:start=reportblock" to "H-2.1") to "one board stands on the other",
            ("ChannelReport:start=sending" to "H-2.2") to "one board stands on the other",
            ("ChannelReport:start=sentblocked" to "H-2.3") to "one board stands on the other",
            ("ChannelReport:start=gone" to "H-3.1") to "one board stands on the other",
            ("ChannelReport:start=refused" to "H-3.2") to "one board stands on the other",
            ("ChannelReport:start=offline" to "H-3.3") to "one board stands on the other",
            ("ChannelReport:start=blocked" to "H-4.1") to "one board stands on the other",
            ("ChannelReport:start=toast" to "H-4.2") to "one board stands on the other",
        )

        /** Pages with rows as a finger holds them, partly beyond the edge. The same rows stand in their place on other pages, where these checks see them. */
        val HELD_ASIDE = setOf("K-2-rows:part=swipes")
        /**
         * Pages, at one size, that an older board draws scrolled away from the newest, whose rows round 5 sets so close that they all fit:
         * the page is at the newest there, and rightly offers no way to it. Each with the reason; on the design list.
         */
        val FITS_NOW = listOf("D-2.2", "Open-1.2", "Open-1.6").associate { "$it, 412 x 915, text 1.0" to "round 5's rows are lower: the board's messages fit, so \"viewing older messages, jump to present\" is not offered" }
        /**
         * Pages, at one size, whose messages the board draws all at once, and which round 5 sets so far apart (a line of the body above each
         * group and day line) that they no longer fit: the page offers the way to the newest, which the board does not draw. On the design list.
         */
        val SCROLLS_NOW = listOf("D-5.2").associate { "$it, 360 x 640, text 1.0" to "round 5's groups and day lines have a line of the body above them: the board's messages no longer fit, so \"viewing older messages, jump to present\" is offered" }
        val BY_PLACE = setOf(nothingLeavesTheSides, noTextIsCut, everyTextIsSeen)

        /** By id, the beginnings of what a page does not have with the largest letters: a sheet is as high as it goes there. */
        val GIVES_WAY = mapOf(
            "K-3-messages:part=emoji" to setOf("Sheet size · "), "Open-3.7" to setOf("Mira · ", "Björn · "), "Open-3.8" to setOf("Mira · "), "E-1.3" to setOf("Sheet size · "),
        )

        /** Pages with something that floats over a list, as designed. */
        val FLOATS = setOf("D-2.2", "Open-1.2", "Open-1.6", "D-5.2", "I-3.2", "States-I-3:where=channel")

        /** By id, the texts that keep their size at every text size, such as initials: what a view marks with fixedSize(). */
        val DO_NOT_GROW: Map<String, Set<String>> = listOf("Start", "A-1.1", "A-1.2", "A-1.3", "Join", "Start:state=noaccount", "Start:state=unknown", "Start:state=otherinstance", "Start:state=wait", "Start:state=madeinvite", "Start:state=unfinished", "Start:state=unknowninvite", "Start:state=forget").associateWith { setOf("D") } + mapOf(
            "Main" to setOf("MI", "SA", "BJ"), "R5-4-no-archive" to setOf("MI", "SA", "BJ"), "R5-4-restoring" to setOf("MI", "SA", "BJ"), "R5-4-restored" to setOf("MI", "SA", "BJ"), "R5-4-some-could-not-be-restored" to setOf("MI", "SA", "BJ"), "Servers" to setOf("MI", "SA", "BJ", "MC", "VA", "BW"), "C-5.1" to setOf("MI", "SA", "BJ", "MC", "VA", "BW"),
            "C-3.1" to setOf("MI", "SA", "BJ"), "C-3.2" to setOf("MI", "SA", "BJ"), "C-4.1" to setOf("MI", "SA", "BJ"), "C-4.2" to setOf("MI", "SA", "BJ"), "C-5.2" to setOf("MI", "SA", "BJ"),
            "K-1-navigation:part=headers" to setOf("MI"), "K-1-navigation:part=servers" to setOf("MC", "VA", "BW"),
            "K-2-rows:part=categories" to setOf("MI", "SA", "BJ", "LI", "AD"), "K-2-rows:part=dms" to setOf("MI", "BJ", "KA", "SA", "LI", "MV"),
            "K-2-rows:part=members" to setOf("SA", "RB", "MI", "BJ", "AD", "LI"), "K-2-rows:part=swipes" to setOf("MI"),
            "K-3-messages" to setOf("BJ", "MI", "LI", "RB", "VE", "SA", "KA"), "K-3-messages:part=cards" to setOf("MI", "RB"), "K-3-messages:part=field" to setOf("MI"), "K-3-messages:part=actions" to setOf("MI"),
            "K-5-calls:part=people" to setOf("AD", "MI", "SA", "BJ", "LI", "KA", "TO", "ED", "FI"),
            "States-C-4:state=actions" to setOf("MI", "SA", "BJ", "MC", "VA", "BW"), "States-C-4:state=owner" to setOf("MI", "SA", "BJ", "MC", "VA", "BW"), "States-C-5:state=never" to setOf("MI", "SA", "BJ", "MC", "VA", "BW"),
            "States-C-4:state=noanswer" to setOf("MI", "SA", "BJ"), "States-C-5:state=failed" to setOf("MI", "SA", "BJ"), "States-C-5:state=unfinished" to setOf("MI", "SA", "BJ"),
            "DMs" to setOf("MI", "BJ", "SA", "LI", "KA"), "R5-2-dm-list-dark-l" to setOf("MI", "BJ", "SA", "LI", "KA"), "R5-2-dm-list-dark-xs" to setOf("MI", "BJ", "SA", "LI", "KA"), "R5-2-dm-list-dark-xxxl" to setOf("MI", "BJ", "SA", "LI", "KA"), "R5-2-dm-list-hc-l" to setOf("MI", "BJ", "SA", "LI", "KA"), "DMs:state=notext" to setOf("MI", "BJ", "SA", "LI", "KA"), "DMs:state=actions" to setOf("MI", "BJ", "SA", "LI", "KA"), "DMs:state=notify" to setOf("MI", "BJ", "SA", "LI", "KA"), "G-1.2" to setOf("MI", "BJ", "SA", "LI", "KA", "MV"),
            "G-1.3" to setOf("MI", "BJ", "SA", "LI", "KA"), "States-G-1:state=refused" to setOf("MI", "BJ", "SA", "LI", "KA"), "States-G-1:state=noanswer" to setOf("MI", "BJ", "SA", "LI", "KA"),
            "Channel:call=none" to setOf("BJ", "MI"), "Channel:call=voice" to setOf("BJ", "MI"), "Channel:messageType=mono" to setOf("BJ", "MI"), "DM:start=none" to setOf("MI"), "DM:start=attach" to setOf("MI"), "DM:start=replying" to setOf("MI"), "DM:start=photo" to setOf("MI"), "E-1.2" to setOf("MI"),
            "DM:start=actions" to setOf("MI"), "D-4.1" to setOf("BJ"), "D-4.2" to setOf("BJ"), "D-4.3" to setOf("MI"), "D-5.1" to setOf("BJ", "AD", "MI"), "D-5.2" to setOf("LI", "BJ"), "AN1-2.1" to setOf("BJ", "MI"),
            "E-1.3" to setOf("MI"), "E-2.1" to setOf("MI"), "E-2.2" to setOf("MI"), "E-2.3" to setOf("MI"), "E-3.2" to setOf("MI"), "44-2.1" to setOf("MI"), "48-1.1" to setOf("KA", "MI"), "States-D-3:message=unknown" to setOf("BJ", "LI", "MI"),
            "41-1.1" to setOf("MI"), "41-2.2" to setOf("BJ", "MI"), "48-1.2" to setOf("BJ", "MI"), "410-1.2" to setOf("BJ", "MI"),
            "414-1.1" to setOf("BJ", "MI"), "414-1.2" to setOf("BJ", "MI"), "D-1.1" to setOf("BJ", "MI"), "D-2.2" to setOf("BJ", "LI", "MI", "SA"),
            "D-3.1" to setOf("BJ", "LI", "MI"), "D-6.1" to setOf("LI", "MI"), "R5-C-markdown-l" to setOf("BJ", "MI"), "R5-C-markdown-xs" to setOf("BJ", "MI"), "R5-A-own-messages-l" to setOf("SA"), "R5-A-own-messages-xs" to setOf("SA"), "R5-A-own-messages-no-colour" to setOf("SA"), "R5-B-top-of-a-conversation-l" to setOf("SA"), "R5-B-top-of-a-conversation-xs" to setOf("SA"), "R5-1-conversation-dark-l" to setOf("BJ", "MI"), "R5-1-conversation-dark-xs" to setOf("BJ", "MI"), "R5-1-conversation-dark-xxxl" to setOf("BJ", "MI"), "R5-1-conversation-hc-l" to setOf("BJ", "MI"), "R5-1-conversation-hc-xs" to setOf("BJ", "MI"), "R5-1-conversation-hc-xxxl" to setOf("BJ", "MI"), "R5-1-direct-conversation" to setOf("MI"), "R5-1-channel-all-parts" to setOf("BJ", "MI"), "R5-1-group-measured" to setOf("BJ", "LI", "MI"), "R5-2-reply-quotes" to setOf("LI", "MI", "SA"), "I-3.2" to setOf("BJ", "LI", "MI"), "D-6.2" to setOf("BJ", "LI", "MI"), "F-1.1" to setOf("MI", "BJ", "LI"), "K-4.2" to setOf("SA"),
            "AN1-1.2" to setOf("BJ", "MI"), "AN1-1.3" to setOf("BJ", "MI"), "DM:state=group" to setOf("LI", "SA"), "States-I-3:where=channel" to setOf("LI", "MI"),
            "D-5.3" to setOf("LI"), "44-2.2" to setOf("LI"), "Open2-1.2" to setOf("LI"), "States-D-5:viewer=failed" to setOf("LI"), "States-D-5:media=playing" to setOf("BJ"),
            "41-3.2" to setOf("BJ", "LI", "MI"), "D-3.2" to setOf("BJ", "LI", "MI"), "States-D-3:message=unchecked" to setOf("BJ"), "I-3.1" to setOf("BJ", "LI"),
            "H-1.1" to setOf("MI", "BJ", "SA", "AD", "LI", "KA", "RB"), "H-1.2" to setOf("MI", "BJ", "SA", "AD", "LI", "KA", "RB"), "G-2.1" to setOf("MI"),
            "ChannelReport:start=none" to setOf("BJ", "MI", "TO"), "ChannelReport:start=actions" to setOf("BJ", "MI", "TO"), "ChannelReport:start=report" to setOf("BJ", "MI", "TO"), "ChannelReport:start=reportblock" to setOf("BJ", "MI", "TO"), "ChannelReport:start=sending" to setOf("BJ", "MI", "TO"), "ChannelReport:start=sent" to setOf("BJ", "MI", "TO"), "ChannelReport:start=sentblocked" to setOf("BJ", "MI"), "ChannelReport:start=gone" to setOf("BJ", "MI"), "ChannelReport:start=refused" to setOf("BJ", "MI", "TO"), "ChannelReport:start=offline" to setOf("BJ", "MI", "TO"), "ChannelReport:start=blocked" to setOf("BJ", "MI"), "ChannelReport:start=toast" to setOf("BJ", "MI"), "H-2.1" to setOf("BJ", "MI", "TO"), "H-2.2" to setOf("BJ", "MI", "TO"), "H-2.3" to setOf("BJ", "MI"), "H-3.1" to setOf("BJ", "MI"), "H-3.2" to setOf("BJ", "MI", "TO"), "H-3.3" to setOf("BJ", "MI", "TO"), "H-4.1" to setOf("BJ", "MI"), "H-4.2" to setOf("BJ", "MI"), "ReportLate" to setOf("TO"),
            "44-4.2" to setOf("MI"), "44-4.3" to setOf("BJ", "MI", "SA"), "44-5.1" to setOf("BJ", "MI", "SA"), "44-5.2" to setOf("MI"),
            "VoicePreview" to setOf("BJ", "MI", "SA"), "J-1.2" to setOf("BJ", "MI", "SA"), "J-2.1" to setOf("BJ", "MI"), "J-2.2" to setOf("BJ", "MI"), "VoiceRoom:people=1" to setOf("AD"), "VoiceRoom:people=2" to setOf("AD", "MI"), "VoiceRoom:people=3" to setOf("AD", "BJ", "MI"), "VoiceRoom:people=4" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:people=5" to setOf("AD", "BJ", "LI", "MI", "SA"), "VoiceRoom:people=14" to setOf("AD", "BJ", "ED", "FI", "GR", "HU", "ID", "JO", "KA", "LI", "MI", "NI", "SA"), "Room1" to setOf("AD"), "Room2" to setOf("AD", "MI"), "Room5" to setOf("AD", "BJ", "LI", "MI", "SA"), "Room14" to setOf("AD", "BJ", "ED", "FI", "GR", "HU", "ID", "JO", "KA", "LI", "MI", "NI", "SA"), "RoomV1" to setOf("AD", "BJ", "LI", "MI", "SA"), "VoiceRoom:tools=none" to setOf("AD", "BJ", "LI", "MI", "SA"), "VoiceRoom:sheet=none" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:sheet=output" to setOf("AD", "BJ", "LI", "MI", "SA"), "VoiceRoom:sheet=person" to setOf("AD", "BJ", "LI", "MI", "SA"), "RoomOutput" to setOf("AD", "BJ", "LI", "MI", "SA"), "RoomPerson" to setOf("AD", "BJ", "LI", "MI", "SA"), "410-2.2" to setOf("AD", "BJ", "MI", "SA"),
            "VoiceRoom:banner=sharing" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=started" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=data" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=ended" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=left" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=weak" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=rejoin" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=modmuted" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=nomic" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=micblocked" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=paused" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=unchecked" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=phonecall" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=moved" to setOf("AD", "KA"), "RoomMoved" to setOf("AD", "KA"), "RoomEnded" to setOf("AD", "BJ", "MI", "SA"), "RoomLeft" to setOf("AD", "BJ", "MI"), "J-3.1" to setOf("AD", "BJ", "MI", "SA"), "J-3.2" to setOf("AD", "BJ", "MI", "SA"), "J-3.3" to setOf("AD", "BJ", "MI", "SA"), "J-4.1" to setOf("AD", "BJ", "MI", "SA"), "J-4.2" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:banner=none" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:ended=none" to setOf("AD", "BJ", "MI", "SA"),
            "Call:start=live" to setOf("MI"), "Call:start=ringing" to setOf("MI"), "Call:start=ended" to setOf("MI"), "Call:start=noanswer" to setOf("MI"), "Call:start=declined" to setOf("MI"), "Call:start=notrung" to setOf("MI"), "Call:start=offline" to setOf("MI"), "Calling" to setOf("MI"), "K-3.1" to setOf("MI"), "K-3.2" to setOf("MI"), "K-3.3" to setOf("MI"), "K-4.1" to setOf("MI"), "410-1.3" to setOf("MI"), "K-2.2" to setOf("MI"), "DMInCall" to setOf("MI"),
            "A-9.1" to setOf("BJ", "MI", "SA"), "A-9.2" to setOf("AD", "BJ", "LI", "MI", "SA"), "AN5-2.3" to setOf("AD", "BJ", "LI", "MI", "SA"), "44-6.1" to setOf("BJ", "MI"),
            "N-2.2" to setOf("BJ", "MI", "SA"), "41-4.1" to setOf("D"), "41-4.2" to setOf("D"), "44-1.1" to setOf("D"), "N-1.2" to setOf("D"), "N-2.1" to setOf("D"),
            "You" to setOf("AD"), "M-1.1" to setOf("AD"), "410-2.1" to setOf("AD"), "M-3.1" to setOf("TO", "VE"), "M-3.2" to setOf("BJ", "KA", "LI", "MI", "SA"),
            "HomeVoice" to setOf("AD", "BJ", "MI", "SA"), "HomePip" to setOf("AD", "BJ", "MI", "SA"), "J-6.3" to setOf("BJ", "MI", "SA"), "ChannelVoice" to setOf("BJ", "MI"), "J-6.2" to setOf("MI"),
            "RoomStarted" to setOf("AD", "BJ", "MI", "SA"), "RoomData" to setOf("AD", "BJ", "MI", "SA"), "RoomWatch" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:stage=none" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:stage=share" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:stage=two" to setOf("AD", "BJ", "LI", "MI", "SA"), "VoiceRoom:stage=sharecam" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:stage=cam" to setOf("AD", "BJ", "MI", "SA"), "RoomTwo" to setOf("AD", "BJ", "LI", "MI", "SA"), "RoomShareCam" to setOf("AD", "BJ", "MI", "SA"), "RoomCam" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:pic=ok" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:pic=starting" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:pic=nosound" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:pic=upright" to setOf("AD", "BJ", "MI", "SA"), "L-1.1" to setOf("AD", "BJ", "MI", "SA"), "L-1.2" to setOf("AD", "BJ", "MI", "SA"), "L-2.1" to setOf("AD", "BJ", "MI", "SA"), "VoiceRoom:selfcam=off" to setOf("AD", "BJ", "MI", "SA"), "RoomWeak" to setOf("AD", "BJ", "MI", "SA"), "RoomRejoin" to setOf("AD", "BJ", "MI", "SA"), "RoomWide:zoom=1" to setOf("MI"), "RoomWide:zoom=2" to setOf("MI"), "RoomWide:chat=off" to setOf("MI"), "RoomWide:controls=on" to setOf("MI"), "RoomWide:mic=on" to setOf("MI"), "RoomWide:mic=off" to setOf("MI"),
            "Open2-1.1" to setOf("TO", "BJ"), "Open2-1.3" to setOf("MI", "BJ"), "Open2-1.4" to setOf("MI", "BJ"), "Open2-1.5" to setOf("MI", "BJ"), "Open2-1.6" to setOf("MI", "BJ"), "Open2-1.7" to setOf("MI", "BJ"), "Open2-1.8" to setOf("MI", "BJ", "LI", "KA"), "Open2-1.9" to setOf("BJ"), "Open2-1.10" to emptySet(), "Open-1.1" to setOf("BJ", "MI"), "Open-1.2" to setOf("BJ", "LI", "MI", "SA"), "Open-1.4" to setOf("MI"), "Open-1.6" to setOf("BJ", "LI", "MI", "SA"), "Open-1.7" to setOf("MI"), "Open-1.8" to setOf("LI"), "Open-1.9" to setOf("BJ", "MI"), "Open-1.10" to setOf("MI"), "Open-1.11" to setOf("BJ", "LI"), "Open-2.6" to setOf("MI"), "Open-3.1" to setOf("LI"), "Open-3.3" to emptySet(), "Open-3.9" to setOf("MI"), "Open-3.10" to setOf("MI"),
            "Open3-A1-threads" to setOf("MI", "BJ", "LI"), "Open3-A2-pins-none" to setOf("BJ"), "Open3-A2-pins-loading" to setOf("BJ"), "Open3-A2-pins-not-loaded" to setOf("BJ"), "Open3-A3-thread-no-replies" to setOf("MI"), "Open3-A3-thread-first-missing" to setOf("BJ", "LI"), "Open3-A3-thread-first-removed" to setOf("BJ", "LI"), "Open3-A4-unread-in-thread" to setOf("MI", "BJ", "LI", "SA"), "Open3-A4-unread-at-message" to setOf("BJ", "MI"), "Open3-A5-removed-in-pins" to setOf("BJ", "LI", "MI"), "Open3-A5-removed-in-thread" to setOf("MI", "BJ", "SA"), "Open3-A6-header-largest-text" to setOf("LI"), "Open3-B1-reaction-added-or-removed" to setOf("BJ", "MI"), "Open3-B2-edit-copy-the-text" to setOf("BJ", "MI"), "Open3-B2-edit-copied" to setOf("BJ", "MI"), "Open3-C1-same-name-one" to setOf("KN"), "Open3-C1-same-name-two" to setOf("KN"),
            "K-4-sheets:part=half" to setOf("MI", "BJ", "SA", "AD", "LI", "KA", "RB"),
        )

        /** Where little of the conversation is left: so many of its newest messages stand there with one line each, and nothing else of it. */
        val HAS_LINES = mapOf(
            "48-1.1, 360 x 640, text 1.0" to 1, "48-1.1, 360 x 640, text 2.0" to 1, "48-1.1, 412 x 915, text 2.0" to 1, "E-2.1, 360 x 640, text 2.0" to 1, "Open-2.6, 360 x 640, text 2.0" to 1, "DM:start=photo, 360 x 640, text 2.0" to 2,
        )
        private val MESSAGE = Regex("([^,·]+), \\d\\d:\\d\\d · (you · )?(.*)")
        private fun List<String>.withLines(lines: Int): List<String> {
            val messages = filter { MESSAGE.matches(it) }
            return filterNot { it == "Today" || it == "New messages" || it in messages.dropLast(lines) }.map { stop -> if (stop in messages) MESSAGE.replace(stop, "\$1 · \$3") else stop }
        }

        val families = familiesToSweep(System.getProperty("dilla.family").orEmpty())
        val likeness = Likeness()
        val floats = Floating()
        val fixed = FixedSizes()
        val spoken = Catalogue.entries.filter { it.read.isNotEmpty() }.associateBy { it.id }
        val order = readInOrder({ spoken[it]?.actions }) { page ->
            // The emoji picker is a whole sheet at the largest text, and has no other size to go to.
            spoken[page.id]?.read?.filterNot { stop -> page.factor > 1f && GIVES_WAY[page.id].orEmpty().any { stop.startsWith(it) } }
                ?.let { stops -> HAS_LINES[page.name]?.let { stops.withLines(it) } ?: stops }
        }

        /** One walk through every page for all the tests: opening a page costs more than looking at it. */
        val found: List<Finding> by lazy {
            screenReaderOn(RuntimeEnvironment.getApplication())
            val sweep = Sweep()
            val checks = listOf(noTextIsCut, everyTextHasAStyle, everyTextIsSeen, everyTargetIsLarge, everyControlIsNamed, noStopHasTooManyActions, nothingLeavesTheSides, nothingStandsInTheBars, order, likeness.look, fixed.look, floats.look)
            sweep.run(families.flatMap { it.built.fixtures }, checks).also {
                val times = sweep.times.map { (kind, times) -> "$kind: ${times.size} pages, ${times.sum()} ms, the slowest ${times.max()} ms\n" }
                File("build/reports").apply { mkdirs() }.resolve("sweep-times.txt").writeText(times.joinToString(""))
            }
        }
    }
}
