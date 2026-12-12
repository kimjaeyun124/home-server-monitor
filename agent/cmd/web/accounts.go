package main

import (
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"database/sql"
	"encoding/base64"
	"encoding/json"
	"errors"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"time"
	"unicode/utf8"

	"golang.org/x/crypto/argon2"
	_ "modernc.org/sqlite"
)

const (
	inviteLifetime  = 24 * time.Hour
	sessionLifetime = 12 * time.Hour
	setupLifetime   = 30 * time.Minute
)

type grants map[string]string
type account struct {
	ID      int64  `json:"id"`
	Name    string `json:"name"`
	Owner   bool   `json:"owner"`
	Access  grants `json:"access"`
	Expires int64  `json:"expires,omitempty"` // 초대 대기 중인 경우에만 지정
}

var errInvalid = errors.New("유효하지 않은 계정 또는 초대")

func openAccounts(path string) (*sql.DB, error) {
	path, err := filepath.Abs(path)
	if err != nil {
		return nil, err
	}
	if err = os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		return nil, err
	}
	f, err := os.OpenFile(path, os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return nil, err
	}
	if err = f.Close(); err != nil {
		return nil, err
	}
	if err = os.Chmod(path, 0600); err != nil {
		return nil, err
	}
	u := url.URL{Scheme: "file", Path: path, RawQuery: "_pragma=foreign_keys(1)&_pragma=busy_timeout(5000)"}
	db, err := sql.Open("sqlite", u.String())
	if err != nil {
		return nil, err
	}
	db.SetMaxOpenConns(1)
	// 초대 수락은 기존 행의 자격 증명만 교체합니다. 비밀번호가 없는 계정으로는 로그인할 수 없습니다.
	_, err = db.Exec(`CREATE TABLE IF NOT EXISTS accounts (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 name TEXT NOT NULL UNIQUE,
 owner INTEGER NOT NULL DEFAULT 0,
 access TEXT NOT NULL DEFAULT '{}',
 password BLOB,
 invitation BLOB UNIQUE,
 expires INTEGER NOT NULL DEFAULT 0,
 CHECK ((password IS NOT NULL AND invitation IS NULL AND expires=0) OR
 (owner=0 AND password IS NULL AND invitation IS NOT NULL AND expires>0))
 );
 CREATE UNIQUE INDEX IF NOT EXISTS one_owner ON accounts(owner) WHERE owner=1;
 CREATE TABLE IF NOT EXISTS sessions (
 digest BLOB PRIMARY KEY,
 account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
 expires INTEGER NOT NULL
 );
 CREATE INDEX IF NOT EXISTS sessions_by_account ON sessions(account);
 CREATE INDEX IF NOT EXISTS expired_sessions ON sessions(expires);`)
	if err != nil {
		db.Close()
		return nil, err
	}
	return db, nil
}

func secret() string {
	var key [32]byte
	rand.Read(key[:])
	return base64.RawURLEncoding.EncodeToString(key[:])
}
func digest(key string) []byte { sum := sha256.Sum256([]byte(key)); return sum[:] }

func validPassword(password string) bool {
	return utf8.RuneCountInString(password) >= 12 && len(password) <= 256 && strings.TrimSpace(password) != ""
}

func passwordHash(password string, salt []byte) []byte {
	// 첫 바이트는 형식 버전입니다. v1은 Argon2id, salt 16바이트와 결과 32바이트입니다.
	if salt == nil {
		salt = make([]byte, 16)
		rand.Read(salt)
	}
	result := append([]byte{1}, salt...)
	return append(result, argon2.IDKey([]byte(password), salt, 2, 19*1024, 1, 32)...)
}

func matches(password string, stored []byte) bool {
	if len(stored) != 49 || stored[0] != 1 {
		// 등록되지 않은 아이디도 동일한 비밀번호 검사를 거칩니다.
		passwordHash(password, make([]byte, 16))
		return false
	}
	return subtle.ConstantTimeCompare(passwordHash(password, stored[1:17]), stored) == 1
}

// 세션에 권한을 복사하지 않습니다. 회수·변경 사항은 다음 요청부터 바로 반영됩니다.
func currentAccount(db *sql.DB, token string) (account, error) {
	var a account
	var raw string
	err := db.QueryRow(`SELECT a.id,a.name,a.owner,a.access FROM accounts a
 JOIN sessions s ON s.account=a.id WHERE s.digest=? AND s.expires>?`, digest(token), time.Now().Unix()).Scan(&a.ID, &a.Name, &a.Owner, &raw)
	if err == nil {
		err = json.Unmarshal([]byte(raw), &a.Access)
	}
	return a, err
}

func listTeam(db *sql.DB) ([]account, error) {
	rows, err := db.Query(`SELECT id,name,owner,access,expires FROM accounts ORDER BY owner DESC,id`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	people := []account{}
	for rows.Next() {
		var a account
		var raw string
		if err := rows.Scan(&a.ID, &a.Name, &a.Owner, &raw, &a.Expires); err != nil {
			return nil, err
		}
		if err := json.Unmarshal([]byte(raw), &a.Access); err != nil {
			return nil, err
		}
		people = append(people, a)
	}
	return people, rows.Err()
}

func exactlyOne(r sql.Result, err error) error {
	if err != nil {
		return err
	}
	if n, err := r.RowsAffected(); err != nil {
		return err
	} else if n != 1 {
		return errInvalid
	}
	return nil
}

func activate(db *sql.DB, setup bool, name, code string, hash []byte) error {
	if setup {
		return exactlyOne(db.Exec(`INSERT OR IGNORE INTO accounts(name,owner,password) VALUES(?,1,?)`, name, hash))
	}
	return exactlyOne(db.Exec(`UPDATE accounts SET password=?,invitation=NULL,expires=0
 WHERE invitation=? AND expires>? AND owner=0 AND password IS NULL`, hash, digest(code), time.Now().Unix()))
}

func newSession(db *sql.DB, name, password string) (string, error) {
	var id int64
	var hash []byte
	err := db.QueryRow(`SELECT id,password FROM accounts WHERE name=? AND password IS NOT NULL`, name).Scan(&id, &hash)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return "", err
	}
	if !matches(password, hash) {
		return "", errInvalid
	}
	token := secret()
	now := time.Now()
	if _, err = db.Exec(`DELETE FROM sessions WHERE expires<=?`, now.Unix()); err != nil {
		return "", err
	}
	// 비밀번호 검사 중 계정이 삭제되거나 암호가 변경된 경우 세션을 만들지 않습니다.
	err = exactlyOne(db.Exec(`INSERT INTO sessions(digest,account,expires)
 SELECT ?,id,? FROM accounts WHERE id=? AND password=?`, digest(token), now.Add(sessionLifetime).Unix(), id, hash))
	return token, err
}

func changePassword(db *sql.DB, id int64, old, next string) error {
	var hash []byte
	if err := db.QueryRow(`SELECT password FROM accounts WHERE id=?`, id).Scan(&hash); err != nil {
		return err
	}
	if !matches(old, hash) {
		return errInvalid
	}
	updated := passwordHash(next, nil)
	tx, err := db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err = exactlyOne(tx.Exec(`UPDATE accounts SET password=? WHERE id=? AND password=?`, updated, id, hash)); err != nil {
		return err
	}
	if _, err = tx.Exec(`DELETE FROM sessions WHERE account=?`, id); err != nil {
		return err
	}
	return tx.Commit()
}
