-- The second write is the known blind spot: the C# only shows a call to this procedure.
CREATE PROCEDURE save_account(id text)
LANGUAGE SQL
AS $$
    INSERT INTO account (id) VALUES (id);
    INSERT INTO account_history (id, change) VALUES (id, 'created');
$$;
