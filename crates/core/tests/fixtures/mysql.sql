SET NAMES utf8mb4;
-- LONGBLOB : un BLOB est limité à 64 Ko, la ligne 2 en contient 5 Mo.
CREATE TABLE tricky (id INT PRIMARY KEY, ubig BIGINT UNSIGNED, dec_ DECIMAL(30,10), j JSON, b LONGBLOB, at DATETIME(6),
  t TIME, d DATE, e ENUM('ok','ko'), s VARCHAR(50) CHARACTER SET utf8mb4, flag TINYINT(1), `order` TEXT);
INSERT INTO tricky VALUES (1, 18446744073709551615, 12345678901234567890.1234567890, '{"a":1}', x'00ff',
  '2026-01-02 03:04:05.123456', '-838:59:59', '2026-01-02', 'ok', 'émoji 🚀', 1, 'r');
INSERT INTO tricky (id, b) VALUES (2, REPEAT(x'ab', 5000000));
CREATE VIEW v_tricky AS SELECT id FROM tricky;
CREATE DEFINER = 'meridian'@'%' FUNCTION add_one(i INT) RETURNS INT DETERMINISTIC RETURN i + 1;
CREATE DEFINER = 'meridian'@'%' PROCEDURE touch() SELECT 1;
CREATE DATABASE meridian_other;
-- L'utilisateur de test ne voit que les bases sur lesquelles il a des droits.
GRANT ALL ON meridian_other.* TO 'meridian'@'%';
