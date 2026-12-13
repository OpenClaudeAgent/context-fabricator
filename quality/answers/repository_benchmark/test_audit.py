import copy
import unittest

from audit import audit, workflow_quote


class ProofAudit(unittest.TestCase):
    def setUp(self):
        self.case = dict(id="A01", scope="demo", query="Result?", expected="Failed",
                         runId=80, requiredAnchors=["action:80:1"])
        self.ref = dict(workflowRun=dict(runId=80, attempt=1, repositoryId=7, reportedHead="abc"),
                        evidence=dict(kind="workflow"), quote="Conclusion: failure")
        self.row = dict(id="A01", scope="demo", problem=None,
                        request=dict(query="Result?", actionsRunId=80, actionsRunAttempt=1,
                                     repositoryId=7, branch="main"),
                        answer=dict(outcome="answered", citations=[self.ref]), citationReopenChecks=[True])

    def test_wrong_attempt_and_missing_verification(self):
        row = copy.deepcopy(self.row)
        row["request"]["actionsRunAttempt"] = 2
        row["citationReopenChecks"] = []
        self.assertEqual(len(audit([self.case], [row])[0]["issues"]), 2)

    def test_reject_duplicate_ids(self):
        with self.assertRaises(ValueError):
            audit([self.case], [self.row, self.row])

    def test_wrong_checkout(self):
        state = dict(repositoryId=7, branch="main", head="def")
        self.assertIn("Workflow belongs to another checkout",
                      audit([self.case], [self.row], {"demo": state})[0]["issues"])

    def test_matches_complete_recorded_field(self):
        wire = {"workflows": [], "runs": [dict(id=80, run_attempt=1, head_sha="abc",
                workflow_id=18, head_repository={"id": 7}, conclusion="failure")]}
        self.assertTrue(workflow_quote(self.ref, wire))
        self.ref["quote"] = "Status: failure"
        self.assertFalse(workflow_quote(self.ref, wire))


if __name__ == "__main__":
    unittest.main()
