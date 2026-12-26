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
        for (family in families) assertEquals(family.id, Catalogue.of(family).map { it.id }.sorted(), family.built.fixtures.map { it.id }.sorted())
        none(found.filter { it.check == null }.map { it.text } + families.flatMap { family -> likeness.problems(family.built.fixtures.map { it.id }, SHOW_THE_SAME) })
    }

    @Test fun whatDoesNotGrowIsOnTheList() = none(families.flatMap { family -> fixed.problems(family.built.fixtures.map { it.id }, DO_NOT_GROW) })

    @Test fun noTextIsCutAtTheLargestSize() = none(noTextIsCut, everyTextHasAStyle, everyTextIsSeen)

    @Test fun everyTargetIsLargeEnough() = none(everyTargetIsLarge)

    @Test fun everyControlHasAName() = none(everyControlIsNamed)

    @Test fun nothingLeavesTheSmallPhone() = none(nothingLeavesTheSides, nothingStandsInTheBars)

    @Test fun itIsReadInTheOrderOfTheList() = none(order)

    private fun none(vararg checks: Check) = none(found.filter { it.check in checks }.map { it.text })
    private fun none(found: List<String>) = assertEquals("${found.size} findings", "", found.joinToString("\n"))

    private companion object {
        /** Ids of a family that show the same on purpose, the first of them first, each with the reason. */
        val SHOW_THE_SAME: Map<Pair<String, String>, String> = emptyMap()

        /** By id, the texts that keep their size at every text size, such as initials: what a view marks with fixedSize(). */
        val DO_NOT_GROW: Map<String, Set<String>> = listOf("Start", "A-1.1", "A-1.2", "A-1.3").associateWith { setOf("D") } + listOf("Main", "AN1-1.1", "410-1.1").associateWith { setOf("MI", "SA", "BJ") }

        val families = familiesToSweep(System.getProperty("dilla.family").orEmpty())
        val likeness = Likeness()
        val fixed = FixedSizes()
        val spoken = Catalogue.entries.filter { it.spoken.isNotEmpty() }.associate { it.id to it.spoken }
        val order = readInOrder(spoken::get)

        /** One walk through every page for all the tests: opening a page costs more than looking at it. */
        val found: List<Finding> by lazy {
            screenReaderOn(RuntimeEnvironment.getApplication())
            val sweep = Sweep()
            val checks = listOf(noTextIsCut, everyTextHasAStyle, everyTextIsSeen, everyTargetIsLarge, everyControlIsNamed, nothingLeavesTheSides, nothingStandsInTheBars, order, likeness.look, fixed.look)
            sweep.run(families.flatMap { it.built.fixtures }, checks).also {
                val times = sweep.times.map { (kind, times) -> "$kind: ${times.size} pages, ${times.sum()} ms, the slowest ${times.max()} ms\n" }
                File("build/reports").apply { mkdirs() }.resolve("sweep-times.txt").writeText(times.joinToString(""))
            }
        }
    }
}
