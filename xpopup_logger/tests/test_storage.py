import csv
import os
import tempfile
import unittest

from xpopup_logger.protocol_parser import ParsedMessage
from xpopup_logger.storage import MessageStorage


class TestMessageStorage(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.db_path = os.path.join(self.tmp.name, "history.db")
        self.att_dir = os.path.join(self.tmp.name, "attachments")
        self.store = MessageStorage(self.db_path, attachments_dir=self.att_dir)

    def tearDown(self):
        self.store.close()
        self.tmp.cleanup()

    def test_save_query_and_auto_learn_peer(self):
        m_in = ParsedMessage(
            direction="IN",
            local_ip="192.168.0.50",
            peer_ip="192.168.0.125",
            sender_nick="5진료실",
            sender_cn="DR5JOO",
            sender_ip="192.168.0.125",
            msg_type="TEXT",
            body_text="환자 차트 확인 부탁드립니다",
            raw_size=2059,
            dedup_key="key1",
        )
        m_out = ParsedMessage(
            direction="OUT",
            local_ip="192.168.0.50",
            peer_ip="192.168.0.125",
            sender_nick="AI발신전용(답장인식불가)",
            sender_cn="NOTISERVER",
            sender_ip="192.168.0.50",
            msg_type="TEXT",
            body_text="[자동알림] 검사 결과 도착",
            raw_size=2100,
            dedup_key="key2",
        )
        id1 = self.store.save_message(m_in, timestamp="2026-12-29 09:00:00")
        id2 = self.store.save_message(m_out, timestamp="2026-12-29 09:01:00")
        self.assertIsNotNone(id1)
        self.assertIsNotNone(id2)

        # Duplicate within 3s should be skipped
        dup = self.store.save_message(m_in, timestamp="2026-12-29 09:00:01")
        self.assertIsNone(dup)

        all_rows = self.store.query_messages()
        self.assertEqual(len(all_rows), 2)
        # Newest first
        self.assertEqual(all_rows[0]["direction"], "OUT")
        # Peer display auto-learned from IN message
        self.assertEqual(all_rows[0]["peer_display"], "5진료실")

        # Hide auto-sender filter
        non_auto = self.store.query_messages(hide_auto=True)
        self.assertEqual(len(non_auto), 1)
        self.assertEqual(non_auto[0]["direction"], "IN")

        # Keyword search
        found = self.store.query_messages(keyword="차트")
        self.assertEqual(len(found), 1)
        self.assertEqual(found[0]["id"], id1)

        # Manual alias override
        self.store.set_peer_alias("192.168.0.125", "5진료실(주원장)")
        aliased = self.store.query_messages(direction="OUT")
        self.assertEqual(aliased[0]["peer_display"], "5진료실(주원장)")

    def test_save_image_attachment_and_csv_export(self):
        m_img = ParsedMessage(
            direction="IN",
            local_ip="192.168.0.50",
            peer_ip="192.168.0.125",
            sender_nick="5진료실",
            sender_cn="DR5JOO",
            sender_ip="192.168.0.125",
            msg_type="IMAGE",
            body_text="캡처 참고",
            images=[(".png", b"\x89PNG\r\n\x1a\nDATA")],
            raw_size=5000,
            dedup_key="imgkey",
        )
        row_id = self.store.save_message(m_img, timestamp="2026-12-29 10:00:00")
        self.assertIsNotNone(row_id)
        rows = self.store.query_messages()
        self.assertEqual(rows[0]["has_image"], 1)
        att_path = rows[0]["attachment_path"]
        self.assertTrue(os.path.isfile(att_path))

        csv_path = os.path.join(self.tmp.name, "export.csv")
        count = self.store.export_csv(csv_path)
        self.assertEqual(count, 1)
        with open(csv_path, "r", encoding="utf-8-sig", newline="") as f:
            data = list(csv.reader(f))
        self.assertEqual(len(data), 2)
        self.assertIn("캡처 참고", data[1])


if __name__ == "__main__":
    unittest.main()
