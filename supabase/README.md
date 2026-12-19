# Supabase (โปรเจกต์ supabase-chatbot)

ที่เก็บภาพหน้าไลฟ์และคอมเมนต์จากแอป ทุกอย่างอยู่ใน schema `phanglive` และ bucket `phanglive-captures` แยกจากระบบอื่นในโปรเจกต์

| ตาราง | เก็บอะไร |
|---|---|
| `devices` | เครื่องที่ติดตั้งแอป (เก็บแค่ SHA-256 ของรหัสลับ) |
| `channels` | ช่อง TikTok (@ไอดี) ของแต่ละเครื่อง |
| `lives` | ไลฟ์แต่ละรอบ (`session_key`: ไลฟ์ที่เปิดจากแอป = session id · ช่องที่เพิ่มด้วย @ไอดี = `x-…:<room id ของ TikTok>` 1 แถวต่อ 1 รอบไลฟ์ ตั้งแต่รุ่น 0.3.1 · รุ่น 0.3.0 รวมทุกรอบของช่องไว้ใน `x-…` แถวเดียว) |
| `comments` | คอมเมนต์: เวลา (`commented_at`), ชื่อ, @ไอดี, ข้อความ, ประเภท, สถานะ |
| `host_times` | เวลาหน้ากล้องของแต่ละคนในแต่ละไลฟ์: ชื่อ, วินาที, ช่วงเวลา (`unknown` = คนที่ไม่อยู่ในรายชื่อรวมกัน) ไม่มีรูปหรือข้อมูลใบหน้า · อ่านง่ายๆ ที่ view `host_hours` |
| `snapshots` | ภาพ: เวลาถ่าย, ที่อยู่ไฟล์ใน bucket (`<device>/@<ช่อง>/<วันที่>/<เวลา>.jpg`), มีวิดีโอไหม |
| `rosters`, `roster_photos` | รายชื่อคนไลฟ์ รูป และข้อมูลใบหน้าที่หลายเครื่องใช้ร่วมกัน (เฉพาะเมื่อเปิดซิงก์ในแอป) เครื่องเข้ารหัสก่อนส่งด้วยรหัสซิงก์ที่ไม่เคยส่งขึ้นมา เปิดอ่านจากตารางไม่ได้ · ผ่าน Edge Function `phanglive-roster` |
| `roster_devices` | เครื่องไหนใช้รหัสซิงก์เดียวกัน เพื่อให้แต่ละเครื่องดึง `host_times` ของเครื่องอื่นในกลุ่มไปรวมชั่วโมง (ไม่ส่งชื่อ ไม่รวม `unknown`) · เลิกซิงก์หรือลบรายชื่อแล้วหายไปเอง |

- แอปเขียนผ่าน Edge Function `phanglive-ingest` เท่านั้น (ตาราง/bucket ไม่มี policy: anon/authenticated อ่านเขียนไม่ได้) ดูข้อมูลได้ใน Supabase Dashboard
- `GET /v1/stored?handle=` ของ `phanglive-ingest` บอกจำนวนภาพและคอมเมนต์ของช่องที่เครื่องนั้นส่งและยังอยู่ตอนนี้ ภาพนับจากไฟล์ใน bucket ลบใน Dashboard แล้วแอปเห็นเลขลดเอง
- ภาพที่เก่ากว่า 90 วันถูกลบเอง (ฟังก์ชันลบทีละ 200 ภาพเป็นระยะระหว่างรับภาพใหม่) · คอมเมนต์เก็บตลอด
- จำกัด: เครื่องใหม่ 200 เครื่อง/ชม. · ภาพ 30 ภาพ/นาที/เครื่อง (≤ 2 MB, JPEG) · คอมเมนต์ 6,000/นาที/เครื่อง

```
deno test supabase/functions/phanglive-ingest/api_test.ts      # เทสต์ฟังก์ชัน
deno test supabase/functions/phanglive-roster/api_test.ts
PHANGLIVE_CLOUD_TEST_URL=<url> cargo test -p phang-desktop cloud::tests::real_server -- --ignored   # แอป ↔ ฟังก์ชันจริง (ช่อง phanglive.test)
```

ตัวอย่างดูคอมเมนต์ของช่อง:

```sql
select l.started_at, c.commented_at, c.nickname, c.unique_id, c.body
from phanglive.comments c
join phanglive.lives l on l.id = c.live_id
join phanglive.channels ch on ch.id = l.channel_id
where ch.handle = 'ชื่อช่อง'
order by c.commented_at;
```

ชั่วโมงไลฟ์รวมรายคนของเดือนนี้ (ถ้าสองเครื่องจับไลฟ์เดียวกัน จะมีสองชุด ให้เลือกเครื่องเดียว):

```sql
select handle, name, round(sum(seconds) / 3600.0, 2) as hours
from phanglive.host_hours
where known and live_started_at >= date_trunc('month', now() at time zone 'Asia/Bangkok') at time zone 'Asia/Bangkok'
group by handle, name order by hours desc;
```
