import unittest

from retrieval import evaluate, score


def hit(start, end):
    return dict(source="github:7:src/lib.rs", trackedRef="refs/heads/main", revision="abc",
                location=dict(path="src/lib.rs", blob="blob", startByte=start*20,
                              endByte=end*20+12, startLine=start, endLine=end))


class RetrievalTest(unittest.TestCase):
    scope = dict(id=7, branch="main", head="abc", path="src/lib.rs")
    question = dict(id="Q", query="Which rule applies?", scope="demo", lines=[[4, 7], [6, 8]])

    def test_new_neighbor_completes_lines_without_inflating_ranking(self):
        pool = [hit(1, 3), hit(4, 6)]
        partial = evaluate(self.question, self.scope, pool, pool)
        self.assertAlmostEqual(partial["recall"], 3/5)
        self.assertEqual(partial["rr"], 0.5)
        final = evaluate(self.question, self.scope, pool, [hit(4, 6), hit(7, 9)])
        self.assertEqual(final["extra"], 1)
        self.assertEqual(final["ndcg"], 1)
        self.assertTrue(final["complete"])

    def test_changed_revision_or_duplicate_cannot_get_credit(self):
        pool = [hit(4, 8)]
        for selected in [pool + pool, [dict(pool[0], revision="other")]]:
            with self.assertRaises(ValueError):
                evaluate(self.question, self.scope, pool, selected)

    def test_returning_only_one_of_two_hits_does_not_shrink_the_ideal(self):
        pool = [hit(4, 5), hit(6, 8)]
        partial = evaluate(self.question, self.scope, pool, pool[:1], 2)
        self.assertLess(partial["ndcg"], 1)

    def test_rank_21_counts_only_at_the_larger_cutoff(self):
        hits = [hit(i, i) for i in range(10, 30)] + [hit(4, 8)]
        row = dict(id="Q", query=self.question["query"], branch="main", repository=7, hits=hits)
        manifest = dict(scopes={"demo": self.scope}, cases=[self.question])
        totals = score(manifest, [row], {})["totals"]
        self.assertEqual(totals["raw20"]["complete"], 0)
        self.assertEqual(totals["raw50"]["complete"], 1)

    def test_missing_question_is_not_silently_dropped(self):
        with self.assertRaises(ValueError):
            score(dict(scopes={"demo": self.scope}, cases=[self.question]), [], {"before": []})


if __name__ == "__main__":
    unittest.main()
