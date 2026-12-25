package chat.dilla.gallery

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
    private val families = familiesToSweep(System.getProperty("dilla.family").orEmpty())
    private val fixtures = families.flatMap { it.built.fixtures }

    @Test fun everyIdOfTheFamilyOpens() {
        for (family in families) assertEquals(family.id, Catalogue.of(family).map { it.id }.sorted(), family.built.fixtures.map { it.id }.sorted())
        none(Sweep().run(fixtures, check = somethingIsDrawn))
    }

    @Test fun noTextIsCutAtTheLargestSize() = none(Sweep().run(fixtures, listOf(Sweep.LARGEST), check = noTextIsCut))

    @Test fun everyTargetIsLargeEnough() = none(Sweep().run(fixtures, check = everyTargetIsLarge))

    @Test fun everyControlHasAName() = none(Sweep().run(fixtures, check = everyControlIsNamed))

    @Test fun nothingLeavesTheSmallPhone() = none(Sweep().run(fixtures, check = nothingLeavesTheSides))

    @Test fun itIsReadInTheOrderOfTheList() {
        screenReaderOn(RuntimeEnvironment.getApplication())
        val spoken = Catalogue.entries.filter { it.spoken.isNotEmpty() }.associate { it.id to it.spoken }
        none(fixtures.filter { it.id in spoken }.flatMap { Sweep().readingProblems(it, spoken.getValue(it.id)) })
    }

    private fun none(found: List<String>) = assertEquals("${found.size} findings", "", found.joinToString("\n"))
}
