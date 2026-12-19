CREATE TYPE mood AS ENUM ('ok', 'ko');
CREATE DOMAIN email AS text;
CREATE TABLE tricky (id int PRIMARY KEY, j jsonb, u uuid, tags text[], nums int[], big numeric(40,10),
  at timestamptz, b bytea, m mood, iv interval, e email, f float8, "order" text);
INSERT INTO tricky VALUES
 (1, '{"a":1,"é":"🚀"}', 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', '{"x,y",NULL,"q\"uote"}', '{1,2}',
  123456789012345678901234567890.1234567890, '2026-01-02 03:04:05+00', '\x00ff', 'ok', '1 day', 'a@b.fr', 'NaN', 'r');
INSERT INTO tricky (id, b) VALUES (2, decode(repeat('ab', 5000000), 'hex'));
CREATE SCHEMA billing; CREATE TABLE billing.invoices (id int);
CREATE VIEW v_tricky AS SELECT id FROM tricky; CREATE MATERIALIZED VIEW mv AS SELECT 1 AS x;
CREATE TABLE parted (id int) PARTITION BY RANGE (id); CREATE TABLE parted_1 PARTITION OF parted FOR VALUES FROM (0) TO (10);
CREATE TABLE big AS SELECT g AS id FROM generate_series(1, 1200000) g; ANALYZE big;
CREATE FUNCTION add_one(i int) RETURNS int LANGUAGE sql AS 'SELECT i + 1';
CREATE FUNCTION add_one(t text) RETURNS text LANGUAGE sql AS 'SELECT t || ''1''';
CREATE PROCEDURE touch() LANGUAGE sql AS 'SELECT 1';
CREATE AGGREGATE my_sum(int) (SFUNC = int4pl, STYPE = int);
CREATE DATABASE meridian_other;
